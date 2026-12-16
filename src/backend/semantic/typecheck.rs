use super::*;
use crate::frontend::formulation::parse_declaration_statement;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;

pub(super) fn collect_numeric_specifications(
    files: &[ParsedSourceFile],
    registry: &mut SignatureRegistry,
    event_log: &mut EventLog,
) {
    for file in files {
        for (item_index, item) in file.document.items.iter().enumerate() {
            let TopLevelItem::Specify(group) = item else {
                continue;
            };
            let row = file
                .item_ids
                .get(item_index)
                .map(|id| id.group_row)
                .unwrap_or_default();
            for item in &group.specify.arguments {
                let (label, specification, target) = match item {
                    SpecifyItem::Decimal(group) => (
                        "decimal",
                        &group.is_.argument,
                        &mut registry.numeric_specifications.decimal,
                    ),
                    SpecifyItem::ZeroOrPositiveInt(group) => (
                        "zeroOrPositiveInt",
                        &group.is_.argument,
                        &mut registry.numeric_specifications.zero_or_positive_int,
                    ),
                    SpecifyItem::PositiveInt(group) => (
                        "positiveInt",
                        &group.is_.argument,
                        &mut registry.numeric_specifications.positive_int,
                    ),
                    SpecifyItem::Int(group) => (
                        "int",
                        &group.is_.argument,
                        &mut registry.numeric_specifications.int,
                    ),
                };
                let Some((ty, signature)) = key_for_type_expression(specification) else {
                    event_log.user_error_at_file_row(
                        Some(ORIGIN),
                        file.path.clone(),
                        row,
                        format!("Specify `{label}: is:` must name a nominal or built-in type"),
                    );
                    continue;
                };
                if target.is_some() {
                    event_log.user_error_at_file_row(
                        Some(ORIGIN),
                        file.path.clone(),
                        row,
                        format!("Specify `{label}:` may be declared only once per collection"),
                    );
                    continue;
                }
                *target = Some(NumericTypeSpecification { ty, signature });
            }
        }
    }
}

pub(super) fn collect_definition_type_metadata(
    item: &TopLevelItem,
    header_shape: &HeaderShape,
    registry: &mut SignatureRegistry,
) {
    let Some(info) = definition_type_info(item, header_shape, registry) else {
        return;
    };

    collect_type_extension_rules(item, &info, registry);
    collect_refinement_extension_rules(item, &info, registry);
    collect_spec_operator_rules(item, &info, registry);
    collect_provided_symbol_rules(item, &info, registry);
    collect_cast_as_rules(item, &info, registry);
    collect_view_rules(item, &info, registry);
    collect_collection_type_signature(item, &info, registry);
    collect_abstract_declaration(item, header_shape, registry);
    let mut info = info;
    inherit_realized_component_types(item, &mut info, registry);
    inherit_refined_component_types(item, &mut info, registry);
    collect_collection_body(item, header_shape, registry);
    collect_equivalence_class(item, header_shape, registry);
    registry.definition_summaries.insert(
        header_shape.shape.signature.clone(),
        DefinitionSummary {
            target_shape: target_shape_of_item(item),
        },
    );
    registry
        .type_infos
        .insert(header_shape.shape.signature.clone(), info);
}

pub(super) fn disambiguation_rule_from_item(item: &TopLevelItem) -> Option<DisambiguationRule> {
    let TopLevelItem::Disambiguates(group) = item else {
        return None;
    };

    let (key, parameters) = disambiguation_key_and_parameters(&group.heading)?;
    let branches = group
        .branches
        .iter()
        .map(|branch| {
            let mut context = TypeContext::default();
            declare_form_or_declaration(&group.heading, &mut context);
            for clause in &branch.when.arguments {
                collect_clause_assumptions(clause, &mut context);
            }
            let requirements = context
                .facts
                .iter()
                .map(|fact| context.normalize_fact(fact))
                .collect();
            DisambiguationBranch {
                requirements,
                substitutions: context.substitutions,
                to: branch.to.argument.clone(),
            }
        })
        .collect();

    Some(DisambiguationRule {
        key,
        parameters,
        branches,
        else_expression: group.else_.as_ref().map(|section| section.argument.clone()),
    })
}

pub(super) fn validate_document_types(
    file: &ParsedSourceFile,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut locator = SourceLocator::new(&file.source);
    // The semantic AST intentionally reduces prose values to `OpenText`. Keep
    // the proto groups alongside it so every quoted text position (including
    // nested documentation and proof items) can be checked uniformly.
    let mut proto_log = EventLog::new();
    let proto_groups = ProtoParser::new(&file.source, &mut proto_log).parse();
    for (index, item) in file.document.items.iter().enumerate() {
        begin_type_info_item(file, index, registry);
        validate_top_level_item_types(
            item,
            proto_groups.get(index),
            file.path.as_path(),
            &mut locator,
            registry,
            event_log,
        );
    }
}

// =============================================================================

struct CapabilityAliasRef<'a> {
    alias: &'a AliasKind,
    source_subject: Option<String>,
    source_requires_literal: bool,
}

/// The definition kinds a top-level `Equivalent:` may group.
const EQUIVALENT_MEMBER_KINDS: [DefinitionKind; 4] = [
    DefinitionKind::Declares,
    DefinitionKind::Defines,
    DefinitionKind::States,
    DefinitionKind::Refines,
];

/// One `to:` command of an `Equivalent:` item, as needed for validation.
struct EquivalentMember<'a> {
    signature: String,
    /// The header parameters used as arguments, in order — `Some` only when every
    /// argument was a bare header parameter (so a `when:` check is meaningful).
    actuals: Option<Vec<String>>,
    command_context: Option<&'a CommandContext>,
}

#[derive(Clone)]
struct ScopedTextFrame {
    name: Option<String>,
    context: TypeContext,
}

struct TheoremLikeSections<'a> {
    heading: Option<&'a CommandHeader>,
    given: Option<&'a GivenSection>,
    where_: Option<&'a WhereSection>,
    then: &'a ThenSection,
    iff: Option<&'a IffSection>,
    aliases: Option<&'a AliasesSection>,
    proto_group: Option<&'a ProtoGroup>,
}

impl<'a> TheoremLikeSections<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        heading: Option<&'a CommandHeader>,
        given: Option<&'a GivenSection>,
        where_: Option<&'a WhereSection>,
        then: &'a ThenSection,
        iff: Option<&'a IffSection>,
        aliases: Option<&'a AliasesSection>,
        proto_group: Option<&'a ProtoGroup>,
    ) -> Self {
        Self {
            heading,
            given,
            where_,
            then,
            iff,
            aliases,
            proto_group,
        }
    }
}

/// Reports each target symbol whose type a `Declares` group states more than
/// once, except when a later specification adds a refinement to the same base
/// type.
///
/// A symbol carries one type, so stating it twice is redundant at best and
/// contradictory at worst. The usual case is a `via` that already types a
/// component — `Declares: G ::= (X, *, e) is \set via X` states `X is \set` — and
/// a `specifies:` item that repeats it. Components the subtype clauses do not reach
/// (`*` and `e` above) still have to be typed in `specifies:`; that is the
/// complementary rule in [`validate_target_symbol_specifications`].
///
/// All of the group's `extends:` subtype clauses count as a *single* source.
/// `extends:` exists precisely so one definition can extend several types, so
/// two clauses may legitimately name the same subject (`X is \bar via (A, B)`
/// and `X is \baz via (B, C)`) or reach the same component through different
/// views. Separate subtype views in `specifies:` may overlap only when their
/// instantiated facts for that component are identical.
///
/// `when:` and `using:` are not specification sources in this sense: `when:`
/// states what a *use* of the command requires and `using:` introduces auxiliary
/// symbols, neither of which is the definition saying what its own target is.
#[derive(Clone, Debug)]
struct TargetSpecificationSite {
    symbol: String,
    source: &'static str,
    facts: Vec<TypeFact>,
    subtype_view: bool,
}

#[derive(Clone, Debug)]
struct VariadicActual {
    values: Vec<String>,
    rows: Option<Vec<usize>>,
    is_symbolic_call: bool,
    symbolic_length: Option<String>,
}

#[derive(Clone, Debug)]
struct ImplicitRefinedInfixSpecResolution {
    base_signature: String,
    base_actuals: Vec<String>,
    refined_type_signature: String,
    refined_type_actuals: Vec<String>,
    base_fact: TypeFact,
    refined_type_fact: TypeFact,
}

#[derive(Clone, Default)]
struct TypeContext {
    facts: Vec<TypeFact>,
    substitutions: Vec<(String, String)>,
    /// The same equivalence edges as `substitutions`, indexed once so the very
    /// frequent normalization path does not rebuild this map for every key.
    substitution_map: HashMap<String, String>,
    collection_literals: HashMap<String, SetExpression>,
    symbols: HashSet<String>,
    defined_symbols: HashSet<String>,
    /// The configured numeric type required by each variadic parameter's
    /// indices. A one-based parameter uses `Specify:positiveInt:is`, while a
    /// zero-based parameter uses `Specify:zeroOrPositiveInt:is`.
    variadic_index_types: HashMap<String, NumericTypeSpecification>,
    active_disambiguations: Vec<DisambiguationKey>,
    defer_unresolved_provided_symbols: bool,
    /// Maps a destructured value (`M` from `M ::= (X, *)`) to its component names
    /// in tuple order, so member access `M.*` can resolve to the `*` component.
    destructured_components: HashMap<String, Vec<String>>,
    /// Maps a symbol variable name (e.g. `xs` from `xs := \\symbol:for{x}`) to
    /// the underlying variable name (`x`) so `\\value:for{xs}` resolves to `x`.
    symbol_targets: HashMap<String, String>,
    /// Maps a `Justification:` entry label (its `[label]` heading, dot-joined) to
    /// its `have:`/`asserting:` group. A labeled specification `(.x.)[:label:]`
    /// whose label is present here is established via the referenced group.
    justifications: Rc<HashMap<String, HaveGroup>>,
    /// Labels declared in the enclosing group's `References:` section.
    reference_labels: Rc<HashSet<String>>,
    /// Item-local expression aliases available while checking prose. The
    /// theorem stores `Aliases:` after `Proof:`, but both belong to the same
    /// structural item, so source order must not hide these aliases from proof
    /// fragments.
    local_expression_aliases: Rc<Vec<ExpressionAlias>>,
    active_local_aliases: Vec<String>,
}

impl TypeContext {
    fn set_reference_labels(&mut self, labels: HashSet<String>) {
        self.reference_labels = Rc::new(labels);
    }

    fn has_reference_label(&self, label: &str) -> bool {
        self.reference_labels.contains(label)
    }

    fn add_fact(&mut self, fact: TypeFact) {
        self.facts.push(fact);
    }

    fn add_substitution(&mut self, left: String, right: String) {
        let representative = std::cmp::min(&left, &right).clone();
        self.substitution_map
            .insert(left.clone(), representative.clone());
        self.substitution_map.insert(right.clone(), representative);
        self.substitutions.push((left, right));
    }

    fn add_collection_literal(&mut self, subject: String, literal: SetExpression) {
        self.collection_literals
            .insert(subject.clone(), literal.clone());
        let normalized = self.normalize_key(&subject);
        self.collection_literals.insert(normalized, literal);
    }

    fn collection_literal(&self, subject: &str) -> Option<&SetExpression> {
        self.collection_literals
            .get(subject)
            .or_else(|| self.collection_literals.get(&self.normalize_key(subject)))
    }

    fn add_destructured_components(&mut self, subject: String, components: Vec<String>) {
        self.destructured_components.insert(subject, components);
    }

    fn add_symbol_target(&mut self, symbol: String, target: String) {
        let unstropped = unstropped_name(&symbol);
        self.symbol_targets.insert(symbol, target.clone());
        self.symbol_targets.insert(unstropped, target);
    }

    fn resolve_symbol_target(&self, symbol: &str) -> Option<String> {
        self.symbol_targets
            .get(symbol)
            .or_else(|| self.symbol_targets.get(&unstropped_name(symbol)))
            .cloned()
    }

    fn reduce_value_for_in_key(&self, key: &str) -> String {
        const PREFIX: &str = "\\\\value:for{";
        if !key.contains(PREFIX) {
            return key.to_owned();
        }
        let mut result = String::with_capacity(key.len());
        let mut index = 0;
        while index < key.len() {
            let rest = &key[index..];
            if let Some(after_prefix) = rest.strip_prefix(PREFIX)
                && let Some(close_rel) = find_matching_closing_brace(after_prefix)
            {
                let inner = after_prefix[..close_rel].trim();
                let total_len = PREFIX.len() + close_rel + 1;
                if let Some(target_name) = unwrap_symbol_for_key(inner) {
                    result.push_str(target_name);
                    index += total_len;
                    continue;
                }
                if let Some(target_name) = self.resolve_symbol_target(inner) {
                    result.push_str(&target_name);
                    index += total_len;
                    continue;
                }
                let reduced_inner = self.reduce_value_for_in_key(inner);
                if reduced_inner != inner {
                    result.push_str(PREFIX);
                    result.push_str(&reduced_inner);
                    result.push('}');
                    index += total_len;
                    continue;
                }
                result.push_str(&rest[..total_len]);
                index += total_len;
                continue;
            }
            let ch = rest.chars().next().expect("non-empty rest");
            result.push(ch);
            index += ch.len_utf8();
        }
        result
    }

    fn destructured_components_of(&self, subject: &str) -> Option<&Vec<String>> {
        self.destructured_components.get(subject).or_else(|| {
            self.destructured_components
                .get(&self.normalize_key(subject))
        })
    }

    fn declare_name(&mut self, name: impl Into<String>) {
        let name = name.into();
        let unstropped = unstropped_name(&name);
        self.symbols.insert(name);
        self.symbols.insert(unstropped);
    }

    fn declare_defined_symbol(&mut self, name: impl Into<String>) {
        let name = name.into();
        let unstropped = unstropped_name(&name);
        self.defined_symbols.insert(name.clone());
        self.defined_symbols.insert(unstropped.clone());
        self.symbols.insert(name);
        self.symbols.insert(unstropped);
    }

    fn has_defined_symbol(&self, name: &str) -> bool {
        self.defined_symbols.contains(name) || self.defined_symbols.contains(&unstropped_name(name))
    }

    fn introduce_symbol(
        &mut self,
        name: &str,
        path: &Path,
        locator: &mut SourceLocator<'_>,
        event_log: &mut EventLog,
    ) -> bool {
        if self.has_defined_symbol(name) {
            emit_error(
                event_log,
                path,
                locator.locate_symbol(name),
                format!("Symbol `{name}` has already been defined"),
            );
            return false;
        }
        self.declare_defined_symbol(name);
        true
    }

    fn has_name(&self, name: &str) -> bool {
        self.symbols.contains(name) || self.symbols.contains(&unstropped_name(name))
    }

    fn set_justifications(&mut self, justifications: HashMap<String, HaveGroup>) {
        self.justifications = Rc::new(justifications);
    }

    fn set_local_expression_aliases(&mut self, aliases: Vec<ExpressionAlias>) {
        self.local_expression_aliases = Rc::new(aliases);
    }

    fn activate_local_alias(&self, key: String) -> Option<Self> {
        if self.active_local_aliases.contains(&key) {
            return None;
        }
        let mut child = self.clone();
        child.active_local_aliases.push(key);
        Some(child)
    }

    fn justification(&self, label: &str) -> Option<&HaveGroup> {
        self.justifications.get(label)
    }

    fn activate_disambiguation(&self, key: &DisambiguationKey) -> Option<Self> {
        if self.active_disambiguations.contains(key) {
            return None;
        }

        let mut child = self.clone();
        child.active_disambiguations.push(key.clone());
        Some(child)
    }

    fn normalize_fact(&self, fact: &TypeFact) -> TypeFact {
        match fact {
            TypeFact::Is {
                subject,
                ty,
                signature,
            } => TypeFact::Is {
                subject: self.normalize_key(subject),
                ty: self.normalize_key(ty),
                signature: signature.clone(),
            },
            TypeFact::Spec {
                subject,
                operator,
                target,
            } => TypeFact::Spec {
                subject: self.normalize_key(subject),
                operator: operator.clone(),
                target: self.normalize_key(target),
            },
            TypeFact::InfixSpec {
                subject,
                signature,
                args,
                target,
            } => TypeFact::InfixSpec {
                subject: self.normalize_key(subject),
                signature: signature.clone(),
                args: args.iter().map(|arg| self.normalize_key(arg)).collect(),
                target: self.normalize_key(target),
            },
            TypeFact::RefinedIs {
                subject,
                ty,
                signature,
                base_ty,
                base_signature,
            } => TypeFact::RefinedIs {
                subject: self.normalize_key(subject),
                ty: self.normalize_key(ty),
                signature: signature.clone(),
                base_ty: self.normalize_key(base_ty),
                base_signature: base_signature.clone(),
            },
            TypeFact::MemberOf {
                subject,
                collection,
            } => TypeFact::MemberOf {
                subject: self.normalize_key(subject),
                collection: self.normalize_key(collection),
            },
            TypeFact::FunctionType {
                subject,
                inputs,
                output,
                variadic_input,
            } => TypeFact::FunctionType {
                subject: self.normalize_key(subject),
                inputs: inputs
                    .iter()
                    .map(|spec| self.normalize_function_type_spec(spec))
                    .collect(),
                output: self.normalize_function_type_spec(output),
                variadic_input: *variadic_input,
            },
        }
    }

    fn normalize_function_type_spec(&self, spec: &FunctionTypeFactSpec) -> FunctionTypeFactSpec {
        match spec {
            FunctionTypeFactSpec::Is { ty, signature } => FunctionTypeFactSpec::Is {
                ty: self.normalize_key(ty),
                signature: signature.clone(),
            },
            FunctionTypeFactSpec::Spec { operator, target } => FunctionTypeFactSpec::Spec {
                operator: operator.clone(),
                target: self.normalize_key(target),
            },
        }
    }

    fn normalize_key(&self, key: &str) -> String {
        let mut result = self.reduce_value_for_in_key(key);
        let max_steps = self
            .substitutions
            .len()
            .saturating_add(self.symbol_targets.len())
            .saturating_add(2);
        for _ in 0..max_steps {
            let substituted = substitute_key(&result, &self.substitution_map);
            let next = self.reduce_value_for_in_key(&substituted);
            if next == result {
                break;
            }
            result = next;
        }
        result
    }
}

#[derive(Clone, Debug)]
struct DescribedFunctionTarget {
    subject: String,
    inputs: Vec<String>,
    output: String,
    variadic_input: FunctionVariadicInput,
}

#[derive(Clone, Debug)]
enum LiteralTypeSubject {
    Leaf(String),
    Tuple(Vec<LiteralTypeSubject>),
    Set(Box<LiteralTypeSubject>),
}

#[derive(Clone, Debug, Default)]
struct WhenParameters {
    required: HashSet<String>,
    allowed: HashSet<String>,
    /// The symbol the definition describes, when the heading also makes it a
    /// parameter — the left operand of a spec-infix heading. `when:` states what
    /// a *use* of the command requires of its operands, so the described symbol
    /// belongs on the `Declares:` target instead and is rejected here.
    described: Option<String>,
}

impl WhenParameters {
    fn require(&mut self, parameter: String) {
        self.allowed.insert(parameter.clone());
        self.required.insert(parameter);
    }

    fn allow(&mut self, parameter: String) {
        self.allowed.insert(parameter);
    }
}

/// Gives a realization the component types of the declaration it realizes.
///
/// Realizing a declaration means supplying values for the symbols it specified,
/// so the components keep the types the declaration gave them while the
/// realization's own `specifies:` says what they are. Copying the declaration's list
/// wholesale also keeps the components in tuple order, which is how they are
/// matched to a destructuring binding.
fn inherit_realized_component_types(
    item: &TopLevelItem,
    info: &mut DefinitionTypeInfo,
    registry: &SignatureRegistry,
) {
    let TopLevelItem::Realizes(group) = item else {
        return;
    };
    let Some(definition) = group.realizes.argument.definition.as_ref() else {
        return;
    };
    let Some(signature) = command_signature_from_key(&key_for_expression(definition)) else {
        return;
    };
    let Some(declared) = registry.type_infos.get(&signature) else {
        return;
    };
    if declared.component_types.is_empty() {
        return;
    }
    info.component_types = declared.component_types.clone();
    info.component_refinements = declared.component_refinements.clone();
    info.component_shapes = declared.component_shapes.clone();
}

/// Gives a structured refinement the component types of the type it refines,
/// strengthened by a component-level `specifies:` clause when present.
///
/// A refinement keeps the underlying tuple intact. For example,
/// `\(commutative)::ring` still destructures as `(X, +, *, 0, 1)`, while its
/// specification can strengthen the inherited type of `*`. Recording that
/// strengthened fact here makes it available whenever a value of the refined
/// type is later destructured.
fn inherit_refined_component_types(
    item: &TopLevelItem,
    info: &mut DefinitionTypeInfo,
    registry: &SignatureRegistry,
) {
    let TopLevelItem::Refines(group) = item else {
        return;
    };
    let Some(tuple) = group
        .refines
        .argument
        .expansion
        .as_ref()
        .and_then(is_subject_first_form)
        .and_then(form_or_declaration_tuple_form)
    else {
        return;
    };
    let component_shapes = tuple_form_component_shapes(tuple);
    let Some(base_info) = matching_refines_base_info(&group.heading, &component_shapes, registry)
    else {
        return;
    };

    let owner = primary_subject_key(&group.refines.argument.subject);
    let components = tuple_form_component_names(tuple);
    let context = TypeContext::default();
    let inherited = instantiate_component_type_facts(base_info, &owner, &components, &context);
    let primary_count = base_info.component_types.len().min(inherited.len());
    let component_types = inherited[..primary_count].to_vec();
    let mut component_refinements = inherited[primary_count..].to_vec();

    if let Some(specifies) = &group.specifies {
        for added in facts_from_declaration_statement(&specifies.argument) {
            if matches!(added, TypeFact::RefinedIs { .. })
                && component_types
                    .iter()
                    .any(|base| merge_additive_type_facts(base, &added).is_some())
                && !component_refinements.contains(&added)
            {
                component_refinements.push(added);
            }
        }
    }

    info.described = Some(owner);
    info.described_subject_shape = base_info.described_subject_shape.clone();
    info.described_expansion_shape = base_info.described_expansion_shape.clone();
    info.component_types = component_types;
    info.component_refinements = component_refinements;
    info.component_shapes = component_shapes;
}

/// Records what a `Defines:` marked `abstractly:` leaves for a `Realizes:` to
/// supply: every `specifies:` item that states a specification but no value.
fn collect_abstract_declaration(
    item: &TopLevelItem,
    header_shape: &HeaderShape,
    registry: &mut SignatureRegistry,
) {
    let TopLevelItem::Defines(group) = item else {
        return;
    };
    if !group.abstractly {
        return;
    }
    let expressed = expresses_bound_symbols(&group.expresses);
    let context = TypeContext::default();
    let mut abstract_facts = Vec::new();
    for statement in specifies_statements(&group.specifies) {
        if !statement_is_abstract(statement, &expressed) {
            continue;
        }
        abstract_facts.extend(facts_from_declaration_statement_in_context(
            statement, &context,
        ));
    }

    registry.abstract_declarations.insert(
        header_shape.shape.signature.clone(),
        AbstractDeclaration { abstract_facts },
    );
}

/// The declaration statements a `specifies:` section states, skipping items that
/// carry no statement of their own (a `have:` group).
fn specifies_statements(
    specifies: &Option<DefinesSpecifiesSection>,
) -> impl Iterator<Item = &DeclarationStatement> {
    specifies
        .iter()
        .flat_map(|specifies| specifies.arguments.iter())
        .filter_map(specifies_item_statement)
}

fn specifies_item_statement(item: &IsOrViaItem) -> Option<&DeclarationStatement> {
    match item {
        IsOrViaItem::Declaration(statement) => Some(statement),
        IsOrViaItem::Labeled { item, .. } => specifies_item_statement(item),
        IsOrViaItem::IsVia(_) | IsOrViaItem::Have(_) => None,
    }
}

/// Whether a `specifies:` item leaves its subject abstract: it states a type or
/// specification but supplies no value, directly or through `expresses:`.
fn statement_is_abstract(statement: &DeclarationStatement, expressed: &BTreeSet<String>) -> bool {
    statement.definition.is_none()
        && statement.relation.is_some()
        && !declaration_subject_keys(statement)
            .iter()
            .all(|subject| expressed.contains(subject))
}

/// The symbols an `expresses:` section supplies a value for.
fn expresses_bound_symbols(expresses: &Option<ExpressesSection>) -> BTreeSet<String> {
    let mut bound = BTreeSet::new();
    let Some(expresses) = expresses else {
        return bound;
    };
    for clause in &expresses.arguments {
        collect_clause_bound_symbols(clause, &mut bound);
    }
    bound
}

/// The symbols a clause supplies a value for. A `piecewise:` group defines the
/// mapping its branches assign to, so its own assignments count too.
fn collect_clause_bound_symbols(clause: &Clause, bound: &mut BTreeSet<String>) {
    match clause {
        Clause::Declaration(statement) => {
            if statement.definition.is_some() {
                bound.extend(declaration_subject_keys(statement));
            }
        }
        Clause::Expression(expression) => {
            if let ExpressionKind::Binary { operator, left, .. } = &expression.kind
                && matches!(operator, BinaryOperator::Equality(_))
            {
                bound.insert(key_for_expression(left));
            }
        }
        Clause::Piecewise(group) => {
            for clause in &group.then.arguments {
                collect_clause_bound_symbols(clause, bound);
            }
            for branch in &group.else_if {
                for clause in &branch.then.arguments {
                    collect_clause_bound_symbols(clause, bound);
                }
            }
            if let Some(else_) = &group.else_ {
                for clause in &else_.arguments {
                    collect_clause_bound_symbols(clause, bound);
                }
            }
        }
        _ => {}
    }
}

/// Records a set-defining command's body (`Defines: X := {x_ : ...} is \set`) so
/// membership in a use of the command can reduce to the body's element condition.
fn collect_collection_body(
    item: &TopLevelItem,
    header_shape: &HeaderShape,
    registry: &mut SignatureRegistry,
) {
    let TopLevelItem::Defines(group) = item else {
        return;
    };
    let Some(definition) = &group.defines.argument.definition else {
        return;
    };
    let body = match &definition.kind {
        ExpressionKind::Set(set) => Some(set),
        _ => coercion_expression_set_literal(definition),
    };
    if let Some(body) = body {
        registry
            .collection_bodies
            .insert(header_shape.shape.signature.clone(), body.clone());
    }
}

/// Record the equivalence class declared by a top-level `Equivalent:` item: the
/// class-naming header plus each `to:` member, each paired with the header
/// parameters its arguments use. `to:` members whose arguments are not all bare
/// names are skipped here (they are reported by `validate_equivalent_item`).
fn collect_equivalence_class(
    item: &TopLevelItem,
    header_shape: &HeaderShape,
    registry: &mut SignatureRegistry,
) {
    let TopLevelItem::Equivalent(group) = item else {
        return;
    };
    // A multi-shape header collects the class once, under its primary shape.
    if registry
        .equivalence_classes
        .iter()
        .any(|class| class.member(&header_shape.shape.signature).is_some())
    {
        return;
    }

    let mut members = vec![EquivalenceMember {
        signature: header_shape.shape.signature.clone(),
        params: header_shape.parameters.clone(),
    }];
    for expression in &group.to.arguments {
        let Some((signature, arguments, _)) = equivalent_to_command_parts(expression) else {
            continue;
        };
        let Some(params) = bare_name_arguments(&arguments) else {
            continue;
        };
        members.push(EquivalenceMember { signature, params });
    }

    if members.len() >= 2 {
        registry
            .equivalence_classes
            .push(EquivalenceClass { members });
    }
}

/// Extracts `(signature, ordered_arguments, optional_command_context)` from a
/// command expression allowed in an `Equivalent:` `to:` section — either an
/// ordinary `\command` or an infix `A \.command./ B` command.
fn equivalent_to_command_parts(
    expression: &Expression,
) -> Option<(String, Vec<&Expression>, Option<&CommandContext>)> {
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. } => equivalent_to_command_parts(expression),
        ExpressionKind::Command(command) => Some((
            shape_for_command_expression(command).signature,
            command_argument_expressions(command),
            command.context.as_ref(),
        )),
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            let mut arguments = Vec::new();
            arguments.push(left.as_ref());
            arguments.extend(infix_command_arguments(command));
            arguments.push(right.as_ref());
            Some((shape_for_infix_command(command).signature, arguments, None))
        }
        _ => None,
    }
}

/// The bare `Name` arguments of a command, in order, or `None` if any argument is
/// not a bare name.
fn bare_name_arguments(arguments: &[&Expression]) -> Option<Vec<String>> {
    arguments
        .iter()
        .map(|argument| match &argument.kind {
            ExpressionKind::Name(name) => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// The form of the object `item` declares (rule 2 of `Equivalent:`).
fn target_shape_of_item(item: &TopLevelItem) -> TargetShape {
    match item {
        TopLevelItem::Declares(group) => declares_target_shape(&group.declares.argument),
        TopLevelItem::Defines(group) => is_subject_shape(&group.defines.argument.subject),
        TopLevelItem::Realizes(group) => is_subject_shape(&group.realizes.argument.subject),
        TopLevelItem::Refines(group) => group
            .refines
            .argument
            .expansion
            .as_ref()
            .map(is_subject_shape)
            .unwrap_or_else(|| is_subject_shape(&group.refines.argument.subject)),
        TopLevelItem::States(_) => TargetShape::Statement,
        _ => TargetShape::Other,
    }
}

fn declares_target_shape(target: &DeclaresTarget) -> TargetShape {
    match target {
        DeclaresTarget::Form(form) => form_shape(form),
        DeclaresTarget::Declaration(statement) => is_subject_shape(&statement.subject),
    }
}

/// The subject and optional expansion shapes of a `Declares:` target as they are
/// written in a `Refines:` statement. Named form declarations are stored as one
/// formulation node, so split them back into their `name ::= form` parts.
fn declares_target_refines_shapes(target: &DeclaresTarget) -> (TargetShape, Option<TargetShape>) {
    match target {
        DeclaresTarget::Form(FormOrDeclaration {
            kind:
                FormOrDeclarationKind::FunctionDeclaration {
                    name: Some(_),
                    form,
                    ..
                },
            ..
        }) => (TargetShape::Name, Some(function_form_shape(form))),
        DeclaresTarget::Form(FormOrDeclaration {
            kind:
                FormOrDeclarationKind::TupleDeclaration {
                    name: Some(_),
                    form,
                },
            ..
        }) => (
            TargetShape::Name,
            Some(TargetShape::Tuple(form.elements.len())),
        ),
        DeclaresTarget::Form(FormOrDeclaration {
            kind: FormOrDeclarationKind::SetDeclaration { name: Some(_), .. },
            ..
        }) => (TargetShape::Name, Some(TargetShape::Set)),
        DeclaresTarget::Form(form) => (form_shape(form), None),
        DeclaresTarget::Declaration(statement) => (
            is_subject_shape(&statement.subject),
            statement.expansion.as_ref().map(is_subject_shape),
        ),
    }
}

fn is_subject_shape(subject: &IsSubject) -> TargetShape {
    match &subject.kind {
        IsSubjectKind::Operator(_) => TargetShape::Operator,
        IsSubjectKind::Forms(forms) => match forms.as_slice() {
            [IsSubjectForm::Form(form)] => form_shape(form),
            _ => TargetShape::Other,
        },
    }
}

fn form_shape(form: &FormOrDeclaration) -> TargetShape {
    match &form.kind {
        FormOrDeclarationKind::Name(_) | FormOrDeclarationKind::MappingParameter { .. } => {
            TargetShape::Name
        }
        FormOrDeclarationKind::FunctionDeclaration { form, .. } => function_form_shape(form),
        FormOrDeclarationKind::TupleDeclaration { form, .. } => {
            TargetShape::Tuple(form.elements.len())
        }
        FormOrDeclarationKind::SetDeclaration { .. } => TargetShape::Set,
        FormOrDeclarationKind::InfixOperator { .. }
        | FormOrDeclarationKind::PrefixOperator { .. }
        | FormOrDeclarationKind::PostfixOperator { .. } => TargetShape::Operator,
    }
}

fn function_form_shape(form: &FunctionForm) -> TargetShape {
    if form.magnetic_placeholder.is_some() || form.variadic_parameter.is_some() {
        TargetShape::VariadicFunction(form.placeholders.len())
    } else {
        TargetShape::Function(form.placeholders.len())
    }
}

fn collect_collection_type_signature(
    item: &TopLevelItem,
    info: &DefinitionTypeInfo,
    registry: &mut SignatureRegistry,
) {
    let TopLevelItem::Declares(group) = item else {
        return;
    };
    if !declares_target_is_collection(&group.declares.argument) {
        return;
    }
    if !registry
        .collection_type_signatures
        .iter()
        .any(|signature| signature == &info.signature)
    {
        registry
            .collection_type_signatures
            .push(info.signature.clone());
    }
}

fn declares_target_is_collection(target: &DeclaresTarget) -> bool {
    match target {
        DeclaresTarget::Form(FormOrDeclaration {
            kind: FormOrDeclarationKind::SetDeclaration { .. },
            ..
        }) => true,
        DeclaresTarget::Declaration(statement) => declaration_has_collection_literal(statement),
        _ => false,
    }
}

fn declaration_has_collection_literal(statement: &DeclarationStatement) -> bool {
    matches!(
        &statement.definition,
        Some(Expression {
            kind: ExpressionKind::Set(_),
            ..
        })
    ) || statement
        .definition
        .as_ref()
        .and_then(coercion_expression_set_literal)
        .is_some()
}

/// Narrows an active type-info recording to the rows of the item about to be
/// walked, so a formulation spelled identically in two items cannot claim the
/// other item's line.
fn begin_type_info_item(file: &ParsedSourceFile, index: usize, registry: &SignatureRegistry) {
    let mut slot = registry.recorder.borrow_mut();
    let Some(recorder) = slot.as_mut() else {
        return;
    };
    let start = file
        .item_ids
        .get(index)
        .map(|id| id.group_row)
        .unwrap_or_default();
    let end = file
        .item_ids
        .get(index + 1)
        .map(|id| id.group_row)
        .unwrap_or(usize::MAX);
    recorder.begin_item(start..end);
}

/// Records the types of `expression` and every sub-expression beneath it, when
/// it is the formulation of a line a type-info pass is collecting.
///
/// Called wherever the walk first reaches a whole formulation — a clause being
/// checked, a clause being assumed — and does nothing at all when no type-info
/// pass is running.
fn record_line_types(expression: &Expression, context: &TypeContext, registry: &SignatureRegistry) {
    let claim = match registry.recorder.borrow_mut().as_mut() {
        Some(recorder) => recorder.claim_expression(expression),
        None => return,
    };
    let Some(claim) = claim else { return };

    // Resolved outside the borrow above: resolving a type reads the registry,
    // and the recorder is borrowed again only to file the finished entries.
    let mut entries = Vec::new();
    collect_type_entries(
        expression,
        0,
        Some(claim.text.clone()),
        context,
        registry,
        &mut entries,
    );
    if let Some(recorder) = registry.recorder.borrow_mut().as_mut() {
        recorder.record(claim, entries);
    }
}

/// The declaration-statement counterpart of [`record_line_types`].
fn record_declaration_line_types(
    statement: &DeclarationStatement,
    context: &TypeContext,
    registry: &SignatureRegistry,
) {
    let claim = match registry.recorder.borrow_mut().as_mut() {
        Some(recorder) => recorder.claim_declaration(statement),
        None => return,
    };
    let Some(claim) = claim else { return };

    let mut entries = vec![TypeEntry {
        depth: 0,
        text: claim.text.clone(),
        types: facts_from_declaration_statement(statement)
            .iter()
            .map(|fact| format!("asserts {}", format_fact(fact)))
            .collect(),
    }];
    if let Some(definition) = &statement.definition {
        collect_type_entries(definition, 1, None, context, registry, &mut entries);
    }
    match &statement.relation {
        Some(DeclarationRelation::Spec { target, .. })
        | Some(DeclarationRelation::InfixSpec { target, .. }) => {
            collect_type_entries(target, 1, None, context, registry, &mut entries);
        }
        Some(DeclarationRelation::Is(_)) | None => {}
    }
    if let Some(recorder) = registry.recorder.borrow_mut().as_mut() {
        recorder.record(claim, entries);
    }
}

/// Appends `expression` and, beneath it, each of its sub-expressions.
fn collect_type_entries(
    expression: &Expression,
    depth: usize,
    label: Option<String>,
    context: &TypeContext,
    registry: &SignatureRegistry,
    entries: &mut Vec<TypeEntry>,
) {
    entries.push(TypeEntry {
        depth,
        text: label.unwrap_or_else(|| key_for_expression(expression)),
        types: resolved_type_predicates(expression, context, registry),
    });
    for child in sub_expressions(expression) {
        collect_type_entries(child, depth + 1, None, context, registry, entries);
    }
}

/// The immediate sub-expressions of `expression`, in source order.
fn sub_expressions(expression: &Expression) -> Vec<&Expression> {
    match &expression.kind {
        ExpressionKind::Name(_)
        | ExpressionKind::InferredName(_)
        | ExpressionKind::VariadicSlice(_)
        | ExpressionKind::SubsetCall(_)
        | ExpressionKind::BuiltinCommand(_) => Vec::new(),
        ExpressionKind::VariadicAssignment { value, .. } => vec![value.as_ref()],
        ExpressionKind::FunctionCall { arguments, .. } => arguments.iter().collect(),
        ExpressionKind::FunctionNamedCall { elements, .. } => {
            elements.iter().map(|element| &element.expression).collect()
        }
        ExpressionKind::MemberCall {
            owner, arguments, ..
        } => std::iter::once(owner.as_ref()).chain(arguments).collect(),
        ExpressionKind::MemberAccess { owner, .. } => vec![owner.as_ref()],
        ExpressionKind::Tuple(elements) => elements
            .iter()
            .filter_map(|element| match element {
                TupleExpressionElement::Expression(expression) => Some(expression),
                TupleExpressionElement::Operator(_) => None,
            })
            .collect(),
        ExpressionKind::Set(set) => set.specs.iter().collect(),
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            vec![expression.as_ref()]
        }
        ExpressionKind::IndexedCall(call) => call.indices.iter().collect(),
        ExpressionKind::Command(command) => command_expression_arguments(command),
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => std::iter::once(left.as_ref())
            .chain(infix_command_arguments(command))
            .chain(std::iter::once(right.as_ref()))
            .collect(),
        ExpressionKind::InfixSpecStatement { left, right, .. } => {
            vec![left.as_ref(), right.as_ref()]
        }
        ExpressionKind::Prefix { expression, .. } | ExpressionKind::Postfix { expression, .. } => {
            vec![expression.as_ref()]
        }
        ExpressionKind::Binary { left, right, .. } => vec![left.as_ref(), right.as_ref()],
        ExpressionKind::SpecStatement(statement) | ExpressionKind::SpecPredicate(statement) => {
            vec![statement.subject.as_ref()]
        }
        ExpressionKind::SpecStatementExpr {
            subject, target, ..
        } => vec![subject.as_ref(), target.as_ref()],
        ExpressionKind::SpecLiteral(literal) => match &literal.form {
            SpecLiteralForm::Spec { target, .. } => vec![target.as_ref()],
            SpecLiteralForm::Is(_) => Vec::new(),
        },
        ExpressionKind::Satisfies { subject, spec } => vec![subject.as_ref(), spec.as_ref()],
        ExpressionKind::Mapping { lhs, rhs } => vec![lhs.as_ref(), rhs.as_ref()],
        ExpressionKind::IsPredicate { subject, command }
        | ExpressionKind::IsNotPredicate { subject, command } => std::iter::once(subject.as_ref())
            .chain(command_expression_arguments(command))
            .collect(),
        ExpressionKind::IsRefinedPredicate { subject, .. }
        | ExpressionKind::IsNotRefinedPredicate { subject, .. }
        | ExpressionKind::IsBuiltinPredicate { subject, .. }
        | ExpressionKind::IsNotBuiltinPredicate { subject, .. }
        | ExpressionKind::IsType { subject, .. } => vec![subject.as_ref()],
        ExpressionKind::Coercion { value, .. } => vec![value.as_ref()],
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => vec![subject.as_ref(), collection.as_ref()],
        ExpressionKind::FreshFor { symbol, target } => vec![symbol.as_ref(), target.as_ref()],
    }
}

/// What the checker knows about `expression`, rendered as predicates about it.
///
/// A value reports the facts its result carries; a name that carries none of its
/// own reports what the context declared about it; and a statement — which has
/// no value type — reports the fact it asserts.
fn resolved_type_predicates(
    expression: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<String> {
    let subject = effective_key_for_expression(expression, context, registry);
    let mut resolving = HashSet::new();
    let mut facts =
        expression_result_facts(expression, &subject, context, registry, &mut resolving);

    if facts.is_empty() {
        let normalized = context.normalize_key(&subject);
        facts = context
            .facts
            .iter()
            .filter(|fact| {
                let fact_subject = fact_subject(fact);
                fact_subject == subject || fact_subject == normalized
            })
            .cloned()
            .collect();
    }

    if facts.is_empty() {
        if let Some(asserted) = fact_from_expression_in_context(expression, context) {
            return vec![format!("asserts {}", format_fact(&asserted))];
        }
        if is_statement_shaped(expression) || is_statement_command(&subject, registry) {
            return vec![format!("is {BUILTIN_STATEMENT_SIGNATURE}")];
        }
    }

    let mut types: Vec<String> = facts.iter().map(format_fact_predicate).collect();
    types.sort();
    types.dedup();
    types
}

/// Whether an expression asserts something rather than denoting a value, judged
/// from its shape alone. Used only as a fallback, when no fact could be resolved
/// and none could be read off the expression either.
fn is_statement_shaped(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::IsType { .. }
        | ExpressionKind::IsPredicate { .. }
        | ExpressionKind::IsNotPredicate { .. }
        | ExpressionKind::IsBuiltinPredicate { .. }
        | ExpressionKind::IsNotBuiltinPredicate { .. }
        | ExpressionKind::IsRefinedPredicate { .. }
        | ExpressionKind::IsNotRefinedPredicate { .. }
        | ExpressionKind::SpecStatement(_)
        | ExpressionKind::SpecPredicate(_)
        | ExpressionKind::SpecStatementExpr { .. }
        | ExpressionKind::InfixSpecStatement { .. }
        | ExpressionKind::MemberOf { .. }
        | ExpressionKind::Satisfies { .. }
        | ExpressionKind::FreshFor { .. } => true,
        ExpressionKind::Binary { operator, .. } => {
            matches!(operator, BinaryOperator::Equality(_))
        }
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            is_statement_shaped(expression)
        }
        _ => false,
    }
}

/// Whether an expression's key names a command declared by an item that states
/// something — those have no value type; they are statements.
fn is_statement_command(key: &str, registry: &SignatureRegistry) -> bool {
    let Some(signature) = command_signature_from_key(key) else {
        return false;
    };
    registry.definitions.get(&signature).is_some_and(|entry| {
        matches!(
            entry.kind,
            DefinitionKind::States
                | DefinitionKind::Axiom
                | DefinitionKind::Theorem
                | DefinitionKind::Conjecture
                | DefinitionKind::Example
        )
    })
}

fn definition_type_info(
    item: &TopLevelItem,
    header_shape: &HeaderShape,
    registry: &SignatureRegistry,
) -> Option<DefinitionTypeInfo> {
    match item {
        TopLevelItem::Declares(group) => Some(type_info_from_parts(
            header_shape,
            &group.heading,
            group.using.as_ref(),
            None,
            group.when.as_ref(),
            None,
            Some(&group.declares),
            group.specifies.as_ref(),
            group.extends.as_ref(),
            None,
            registry,
        )),
        TopLevelItem::Defines(group) => Some(type_info_from_parts(
            header_shape,
            &group.heading,
            group.using.as_ref(),
            None,
            group.when.as_ref(),
            Some(&group.defines.argument),
            None,
            None,
            None,
            group.specifies.as_ref(),
            registry,
        )),
        TopLevelItem::Realizes(group) => Some(type_info_from_parts(
            header_shape,
            &group.heading,
            group.using.as_ref(),
            None,
            group.when.as_ref(),
            Some(&group.realizes.argument),
            None,
            None,
            None,
            group.specifies.as_ref(),
            registry,
        )),
        TopLevelItem::Refines(group) => Some(type_info_from_parts(
            header_shape,
            &group.heading,
            group.using.as_ref(),
            None,
            group.when.as_ref(),
            None,
            None,
            None,
            None,
            None,
            registry,
        )),
        TopLevelItem::States(group) => Some(type_info_from_parts(
            header_shape,
            &group.heading,
            group.using.as_ref(),
            None,
            group.when.as_ref(),
            None,
            None,
            None,
            None,
            None,
            registry,
        )),
        TopLevelItem::Axiom(group) => group.heading.as_ref().map(|heading| {
            type_info_from_parts(
                header_shape,
                heading,
                None,
                group.given.as_ref(),
                None,
                None,
                None,
                None,
                None,
                None,
                registry,
            )
        }),
        TopLevelItem::Theorem(group) => group.heading.as_ref().map(|heading| {
            type_info_from_parts(
                header_shape,
                heading,
                None,
                group.given.as_ref(),
                None,
                None,
                None,
                None,
                None,
                None,
                registry,
            )
        }),
        TopLevelItem::Conjecture(group) => group.heading.as_ref().map(|heading| {
            type_info_from_parts(
                header_shape,
                heading,
                None,
                group.given.as_ref(),
                None,
                None,
                None,
                None,
                None,
                None,
                registry,
            )
        }),
        TopLevelItem::Example(group) => group.heading.as_ref().map(|heading| {
            type_info_from_parts(
                header_shape,
                heading,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                registry,
            )
        }),
        TopLevelItem::Equivalent(group) => Some(type_info_from_parts(
            header_shape,
            &group.heading,
            group.using.as_ref(),
            None,
            group.when.as_ref(),
            None,
            None,
            None,
            None,
            None,
            registry,
        )),
        _ => None,
    }
}

fn type_info_from_parts(
    header_shape: &HeaderShape,
    heading: &CommandHeader,
    using: Option<&UsingSection>,
    given: Option<&GivenSection>,
    when: Option<&WhenSection>,
    defines: Option<&DeclarationStatement>,
    declares: Option<&DeclaresSection>,
    declares_specifies: Option<&DeclaresSpecifiesSection>,
    extends: Option<&ExtendsSection>,
    defines_specifies: Option<&DefinesSpecifiesSection>,
    registry: &SignatureRegistry,
) -> DefinitionTypeInfo {
    let described = declares.map(|declares| &declares.argument);
    let mut context = TypeContext::default();
    declare_header_symbols(heading, &mut context, registry);
    let using_parameters = collect_using_parameter_names(using);
    let given_parameters = collect_given_parameter_names(given);

    if let Some(using) = using {
        for statement in &using.arguments {
            declare_is_subject(&statement.subject, &mut context);
            if let Some(expansion) = &statement.expansion {
                declare_is_subject(expansion, &mut context);
            }
            for fact in facts_from_declaration_statement_in_context(statement, &context) {
                context.add_fact(fact);
            }
        }
    }

    if let Some(given) = given {
        for statement in &given.arguments {
            declare_is_subject(&statement.subject, &mut context);
            if let Some(expansion) = &statement.expansion {
                declare_is_subject(expansion, &mut context);
            }
            for fact in facts_from_declaration_statement_in_context(statement, &context) {
                context.add_fact(fact);
            }
            if let Some((left, right)) = declaration_substitution(statement) {
                context.add_substitution(left, right);
            }
        }
    }

    if let Some(when) = when {
        for clause in &when.arguments {
            collect_clause_assumptions(clause, &mut context);
        }
    }

    // Concrete component definitions in a `Defines:`/`Realizes:`/`Declares:` `specifies:`
    // section remain available when a view follows through a named component.
    if let Some(specifies) = defines_specifies {
        for statement in specifies
            .arguments
            .iter()
            .filter_map(specifies_item_statement)
        {
            if let Some((left, right)) = declaration_substitution(statement) {
                context.add_substitution(left, right);
            }
        }
    }
    if let Some(specifies) = declares_specifies {
        for statement in specifies
            .arguments
            .iter()
            .filter_map(specifies_item_statement)
        {
            if let Some((left, right)) = declaration_substitution(statement) {
                context.add_substitution(left, right);
            }
        }
    }

    let requirements = context
        .facts
        .iter()
        .map(|fact| context.normalize_fact(fact))
        .collect();
    let mut outputs: Vec<TypeFact> = defines
        .map(|statement| {
            facts_from_declaration_statement_in_context(statement, &context)
                .into_iter()
                .map(|fact| context.normalize_fact(&fact))
                .collect()
        })
        .unwrap_or_default();
    if let Some(fact) = described
        .and_then(|target| function_type_fact_from_declares(target, declares_specifies, &context))
    {
        outputs.push(context.normalize_fact(&fact));
    }

    let component_types = match (declares, defines) {
        (Some(declares), _) => {
            component_type_facts(declares, extends, declares_specifies, &context, registry)
        }
        // A `Defines:`/`Realizes:` takes its component types from `specifies:`, so a
        // value of the declaration can be destructured the same way.
        (None, Some(statement)) => {
            defines_component_type_facts(statement, defines_specifies, &context)
        }
        (None, None) => Vec::new(),
    };
    let component_refinements = match (declares, defines) {
        (Some(declares), _) => component_refinement_facts(
            declares,
            extends,
            declares_specifies,
            &component_types,
            &context,
            registry,
        ),
        (None, Some(statement)) => defines_component_refinement_facts(
            statement,
            defines_specifies,
            &component_types,
            &context,
        ),
        (None, None) => Vec::new(),
    };
    let component_shapes = match (described, defines) {
        (Some(target), _) => declares_target_component_shapes(target),
        (None, Some(statement)) => declaration_component_shapes(statement),
        (None, None) => Vec::new(),
    };
    let (described_subject_shape, described_expansion_shape) = described
        .map(declares_target_refines_shapes)
        .map(|(subject, expansion)| (Some(subject), expansion))
        .unwrap_or((None, None));
    let set_element_target = described.and_then(declares_target_set_target).cloned();
    let set_element_types = set_element_target
        .as_ref()
        .map(|target| set_element_type_facts(target, declares_specifies, &context))
        .unwrap_or_default();
    let parameter_destructurings = destructured_parameters(heading, &context);
    let inferred_parameters = collect_inferred_parameter_names(when);

    DefinitionTypeInfo {
        signature: header_shape.shape.signature.clone(),
        type_key: header_shape.type_key.clone(),
        parameters: header_shape.parameters.clone(),
        arg_groups: header_shape.shape.arg_groups.clone(),
        variadic_parameters: header_variadic_parameters(heading)
            .into_iter()
            .filter(|variadic| header_shape.parameters.contains(&variadic.name))
            .cloned()
            .collect(),
        hidden_parameters: header_shape.hidden_parameters.clone(),
        using_parameters,
        given_parameters,
        requirements,
        outputs,
        substitutions: context.substitutions,
        defined_subject: defines.map(|statement| primary_subject_key(&statement.subject)),
        defined_value: defines
            .and_then(|statement| statement.definition.as_ref())
            .map(|definition| key_for_expression(definition)),
        described: described.map(described_target_subject_key),
        described_subject_shape,
        described_expansion_shape,
        component_types,
        component_refinements,
        component_shapes,
        set_element_target,
        set_element_types,
        parameter_destructurings,
        inferred_parameters,
    }
}

fn declares_target_set_target(target: &DeclaresTarget) -> Option<&SetTarget> {
    let form = match target {
        DeclaresTarget::Form(form) => Some(form),
        DeclaresTarget::Declaration(statement) => is_subject_first_form(&statement.subject)
            .or_else(|| statement.expansion.as_ref().and_then(is_subject_first_form)),
    }?;
    match &form.kind {
        FormOrDeclarationKind::SetDeclaration { form, .. } => Some(&form.target),
        _ => None,
    }
}

fn set_element_type_facts(
    target: &SetTarget,
    specifies: Option<&DeclaresSpecifiesSection>,
    context: &TypeContext,
) -> Vec<TypeFact> {
    let Some(specifies) = specifies else {
        return Vec::new();
    };
    let mut target_names = BTreeSet::new();
    collect_set_target_names(target, &mut target_names);
    specifies
        .arguments
        .iter()
        .flat_map(|item| facts_from_is_or_via_item_in_context(item, context))
        .filter(|fact| target_names.contains(fact_subject(fact)))
        .map(|fact| context.normalize_fact(&fact))
        .collect()
}

/// The `?`-suffixed inferred parameter names appearing in a definition's `when:`
/// requirements (e.g. `A`, `B` in `g is \function:on{A?}:to{B?}`, or `U` in
/// `A \:subset:/ U?`).
fn collect_inferred_parameter_names(when: Option<&WhenSection>) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(when) = when {
        for clause in &when.arguments {
            if let Clause::Declaration(statement) = clause
                && let Some(relation) = &statement.relation
            {
                match relation {
                    DeclarationRelation::Is(ty) => {
                        collect_inferred_names_in_type_expression(ty, &mut names);
                    }
                    DeclarationRelation::Spec { target, .. } => {
                        collect_inferred_names_in_expression(target, &mut names);
                    }
                    DeclarationRelation::InfixSpec { spec, target } => {
                        for arg in infix_spec_arguments(spec) {
                            collect_inferred_names_in_expression(arg, &mut names);
                        }
                        collect_inferred_names_in_expression(target, &mut names);
                    }
                }
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

fn collect_inferred_names_in_expression(expression: &Expression, names: &mut Vec<String>) {
    match &expression.kind {
        ExpressionKind::InferredName(name) => names.push(name.clone()),
        ExpressionKind::Command(command) => {
            for argument in command_expression_arguments(command) {
                collect_inferred_names_in_expression(argument, names);
            }
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            collect_inferred_names_in_expression(left, names);
            for argument in infix_command_arguments(command) {
                collect_inferred_names_in_expression(argument, names);
            }
            collect_inferred_names_in_expression(right, names);
        }
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            collect_inferred_names_in_expression(expression, names);
        }
        ExpressionKind::Coercion { value, ty, .. } => {
            collect_inferred_names_in_expression(value, names);
            collect_inferred_names_in_type_expression(ty, names);
        }
        ExpressionKind::IsType { subject, ty } => {
            collect_inferred_names_in_expression(subject, names);
            collect_inferred_names_in_type_expression(ty, names);
        }
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => {
            collect_inferred_names_in_expression(subject, names);
            collect_inferred_names_in_expression(collection, names);
        }
        ExpressionKind::FreshFor { symbol, target } => {
            collect_inferred_names_in_expression(symbol, names);
            collect_inferred_names_in_expression(target, names);
        }
        _ => {}
    }
}

fn collect_inferred_names_in_type_expression(ty: &TypeExpression, names: &mut Vec<String>) {
    match ty {
        TypeExpression::Tuple(tuple) => {
            for spec in &tuple.elements {
                collect_inferred_names_in_function_type_spec(spec, names);
            }
            return;
        }
        TypeExpression::Set(set) => {
            match &set.element {
                SetTypeElement::Spec(spec) => {
                    collect_inferred_names_in_function_type_spec(spec, names)
                }
                SetTypeElement::Tuple(tuple) => {
                    for spec in &tuple.elements {
                        collect_inferred_names_in_function_type_spec(spec, names);
                    }
                }
            }
            return;
        }
        TypeExpression::Function(function) => {
            for spec in function
                .inputs
                .iter()
                .chain(std::iter::once(&function.output))
            {
                if let FunctionTypeSpecKind::Is(ty) = &spec.kind {
                    collect_inferred_names_in_type_expression(ty, names);
                }
            }
            return;
        }
        _ => {}
    }
    let arguments = match ty {
        TypeExpression::Command(command) => command_expression_arguments(command),
        TypeExpression::RefinedCommand(command) => refined_command_expression_arguments(command),
        _ => return,
    };
    for argument in arguments {
        if let ExpressionKind::InferredName(name) = &argument.kind {
            names.push(name.clone());
        }
    }
}

fn collect_inferred_names_in_function_type_spec(spec: &FunctionTypeSpec, names: &mut Vec<String>) {
    if let FunctionTypeSpecKind::Is(ty) = &spec.kind {
        collect_inferred_names_in_type_expression(ty, names);
    }
}

/// Type facts for the components of a destructuring describes target, in tuple
/// order. Each component's type is drawn from the definition's `is … via …`
/// clauses first (its components inherit the extended type's component types)
/// and then `specifies:` for any component no `via` covers. Facts are normalized
/// so they can be re-substituted when another definition destructures a value of
/// this type.
fn component_type_facts(
    declares: &DeclaresSection,
    extends: Option<&ExtendsSection>,
    specifies: Option<&DeclaresSpecifiesSection>,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let component_names = declares_target_component_names(&declares.argument);
    if component_names.is_empty() {
        return Vec::new();
    }
    let fact_context =
        declares_component_fact_context(declares, extends, specifies, context, registry);

    component_names
        .iter()
        .filter_map(|name| {
            fact_context
                .facts
                .iter()
                .find(|fact| fact_subject(fact) == name)
                .map(|fact| fact_context.normalize_fact(fact))
        })
        .collect()
}

fn component_refinement_facts(
    declares: &DeclaresSection,
    extends: Option<&ExtendsSection>,
    specifies: Option<&DeclaresSpecifiesSection>,
    component_types: &[TypeFact],
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let fact_context =
        declares_component_fact_context(declares, extends, specifies, context, registry);
    additive_component_refinements(&fact_context, component_types)
}

fn declares_component_fact_context(
    declares: &DeclaresSection,
    extends: Option<&ExtendsSection>,
    specifies: Option<&DeclaresSpecifiesSection>,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> TypeContext {
    let mut fact_context = context.clone();
    for clause in extends_clauses(declares, extends) {
        for fact in facts_from_extends_clause_in_context(clause, &fact_context) {
            fact_context.add_fact(fact);
        }
        for fact in facts_from_extends_via(clause, &fact_context, registry) {
            fact_context.add_fact(fact);
        }
    }
    if let Some(specifies) = specifies {
        for item in &specifies.arguments {
            if let Some(statement) = specifies_item_statement(item)
                && let Some((left, right)) = declaration_substitution(statement)
            {
                fact_context.add_substitution(left, right);
            }
            for fact in facts_from_is_or_via_item_in_context(item, &fact_context) {
                fact_context.add_fact(fact);
            }
            for fact in facts_from_is_or_via_views(item, &fact_context, registry) {
                fact_context.add_fact(fact);
            }
        }
    }
    fact_context
}

/// Type facts for the components of a destructuring `Defines:`/`Realizes:`
/// target, in tuple order, taken from the group's `specifies:`.
///
/// This is the `Defines` counterpart of [`component_type_facts`]: it is what
/// lets `Y ::= (N, 0, succ) := \naturals` type `N`, `0` and `succ`.
fn defines_component_type_facts(
    statement: &DeclarationStatement,
    specifies: Option<&DefinesSpecifiesSection>,
    context: &TypeContext,
) -> Vec<TypeFact> {
    let component_names = declaration_component_names(statement);
    if component_names.is_empty() {
        return Vec::new();
    }
    let fact_context = defines_component_fact_context(specifies, context);

    component_names
        .iter()
        .filter_map(|name| {
            fact_context
                .facts
                .iter()
                .find(|fact| fact_subject(fact) == name)
                .map(|fact| fact_context.normalize_fact(fact))
        })
        .collect()
}

fn defines_component_refinement_facts(
    _statement: &DeclarationStatement,
    specifies: Option<&DefinesSpecifiesSection>,
    component_types: &[TypeFact],
    context: &TypeContext,
) -> Vec<TypeFact> {
    let fact_context = defines_component_fact_context(specifies, context);
    additive_component_refinements(&fact_context, component_types)
}

fn defines_component_fact_context(
    specifies: Option<&DefinesSpecifiesSection>,
    context: &TypeContext,
) -> TypeContext {
    let mut fact_context = context.clone();
    for item in specifies
        .into_iter()
        .flat_map(|specifies| specifies.arguments.iter())
    {
        if let Some(statement) = specifies_item_statement(item)
            && let Some((left, right)) = declaration_substitution(statement)
        {
            fact_context.add_substitution(left, right);
        }
        for fact in facts_from_is_or_via_item_in_context(item, &fact_context) {
            fact_context.add_fact(fact);
        }
    }
    fact_context
}

fn additive_component_refinements(
    context: &TypeContext,
    component_types: &[TypeFact],
) -> Vec<TypeFact> {
    let mut result = Vec::new();
    for fact in &context.facts {
        let normalized = context.normalize_fact(fact);
        if !matches!(normalized, TypeFact::RefinedIs { .. }) {
            continue;
        }
        if component_types
            .iter()
            .any(|base| merge_additive_type_facts(base, &normalized).is_some())
            && !result.contains(&normalized)
        {
            result.push(normalized);
        }
    }
    result
}

/// Combines a base/refined fact with an additive refinement of the same base.
/// The newly stated adjectives are placed first, matching how a refinement such
/// as `commutative ring` reads before its inherited `associative` property.
fn merge_additive_type_facts(inherited: &TypeFact, added: &TypeFact) -> Option<TypeFact> {
    let TypeFact::RefinedIs {
        subject,
        ty,
        signature,
        base_ty,
        base_signature,
    } = added
    else {
        return None;
    };
    if fact_subject(inherited) != subject {
        return None;
    }

    let (inherited_ty, inherited_signature) = match inherited {
        TypeFact::Is { signature, .. } if signature == base_signature => {
            return Some(added.clone());
        }
        TypeFact::RefinedIs {
            ty,
            signature,
            base_signature: inherited_base_signature,
            ..
        } if inherited_base_signature == base_signature => (ty, signature),
        _ => return None,
    };

    let combined_ty = merge_refined_keys(ty, inherited_ty, base_ty)?;
    let combined_signature = merge_refined_keys(signature, inherited_signature, base_signature)?;
    Some(TypeFact::RefinedIs {
        subject: subject.clone(),
        ty: combined_ty,
        signature: combined_signature,
        base_ty: base_ty.clone(),
        base_signature: base_signature.clone(),
    })
}

fn merge_refined_keys(added: &str, inherited: &str, base: &str) -> Option<String> {
    let added_segments = split_refined_key(added)?;
    let inherited_segments = split_refined_key(inherited)?;
    let base_segment = base.strip_prefix('\\')?;
    if added_segments.last()? != base_segment {
        return None;
    }

    let mut refinements = Vec::new();
    for segment in added_segments[..added_segments.len() - 1]
        .iter()
        .chain(&inherited_segments[..inherited_segments.len() - 1])
    {
        if !refinements.contains(segment) {
            refinements.push(segment.clone());
        }
    }
    refinements.push(base_segment.to_owned());
    Some(format!("\\{}", refinements.join("::")))
}

/// The tuple form a declaration destructures, e.g. `(N, 0, succ(n_))` for
/// `Nb ::= (N, 0, succ(n_))`.
fn declaration_tuple_form(statement: &DeclarationStatement) -> Option<&TupleForm> {
    statement
        .expansion
        .as_ref()
        .and_then(is_subject_first_form)
        .and_then(form_or_declaration_tuple_form)
}

fn declaration_component_names(statement: &DeclarationStatement) -> Vec<String> {
    declaration_tuple_form(statement)
        .map(tuple_form_component_names)
        .unwrap_or_default()
}

fn declaration_component_shapes(statement: &DeclarationStatement) -> Vec<TargetShape> {
    declaration_tuple_form(statement)
        .map(tuple_form_component_shapes)
        .unwrap_or_default()
}

/// The type facts one subtype clause states.
///
/// An operator-form subject (`x_ * y_ is \function:…`) states its facts about
/// the operator itself, since `*` is how such a target is named everywhere
/// else — in `specifies:`, in a `Refines:` of the same form, and in member
/// access.
fn facts_from_extends_clause(clause: ExtendsClause<'_>) -> Vec<TypeFact> {
    retarget_operator_subject(
        facts_from_declaration_statement(clause.statement),
        clause.statement,
    )
}

fn facts_from_extends_clause_in_context(
    clause: ExtendsClause<'_>,
    context: &TypeContext,
) -> Vec<TypeFact> {
    retarget_operator_subject(
        facts_from_declaration_statement_in_context(clause.statement, context),
        clause.statement,
    )
}

/// Rewrites facts about an operator form (`x_ * y_`) to be about the operator
/// (`*`).
fn retarget_operator_subject(
    facts: Vec<TypeFact>,
    statement: &DeclarationStatement,
) -> Vec<TypeFact> {
    let Some(operator) = subject_operator_name(&statement.subject) else {
        return facts;
    };
    let substitutions = HashMap::from([(primary_subject_key(&statement.subject), operator)]);
    facts
        .iter()
        .map(|fact| substitute_fact(fact, &substitutions))
        .collect()
}

/// The operator an operator-form subject (`x_ * y_`, `-x_`, `x_!`) names.
fn subject_operator_name(subject: &IsSubject) -> Option<String> {
    let form = is_subject_first_form(subject)?;
    match &form.kind {
        FormOrDeclarationKind::InfixOperator { operator, .. }
        | FormOrDeclarationKind::PrefixOperator { operator, .. }
        | FormOrDeclarationKind::PostfixOperator { operator, .. } => Some(operator.text.clone()),
        _ => None,
    }
}

/// The type facts a `<subject> is <Type> via <via>` clause assigns to the `via`
/// symbols. `via X` with a plain `\set` gives `X is \set`. `via (X, *)` onto a
/// tuple type maps the extended type's components positionally, so
/// `S is \magma via (X, *)` yields `X is \set` and `* is \binary.operation:on{S}`
/// by following `\magma`'s own component types (with its subject replaced by `S`).
fn facts_from_extends_via(
    clause: ExtendsClause<'_>,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let Some(via) = clause.via else {
        return Vec::new();
    };
    let Some(DeclarationRelation::Is(ty)) = &clause.statement.relation else {
        return Vec::new();
    };
    let subject = primary_subject_key(&clause.statement.subject);
    facts_from_type_via(&subject, ty, via, context, registry)
}

/// The component facts assigned by a `specifies:` `is ... via ...` item,
/// including through a `[:label:]` wrapper.
fn facts_from_is_or_via_views(
    item: &IsOrViaItem,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    match item {
        IsOrViaItem::IsVia(statement) => facts_from_is_via_view(statement, context, registry),
        IsOrViaItem::Labeled { item, .. } => facts_from_is_or_via_views(item, context, registry),
        IsOrViaItem::Declaration(_) | IsOrViaItem::Have(_) => Vec::new(),
    }
}

fn facts_from_is_via_view(
    statement: &IsViaStatement,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let subject = primary_subject_key(&statement.is_statement.subject);
    facts_from_type_via(
        &subject,
        &statement.is_statement.ty,
        &statement.via,
        context,
        registry,
    )
}

fn facts_from_type_via(
    subject: &str,
    ty: &TypeExpression,
    via: &FormOrDeclaration,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    match &via.kind {
        FormOrDeclarationKind::Name(name) => {
            fact_from_type_key_assertion(name.clone(), ty, context)
                .into_iter()
                .collect()
        }
        FormOrDeclarationKind::TupleDeclaration { form, .. } => {
            let via_names = tuple_form_component_names(form);
            let Some(info) = component_type_info_for_via(ty, context, registry) else {
                return Vec::new();
            };
            if info.component_types.len() != via_names.len() {
                return Vec::new();
            }
            instantiate_component_type_facts(info, subject, &via_names, context)
        }
        _ => Vec::new(),
    }
}

/// Component metadata for a type used by a `via` view. A refinement preserves
/// its base type's component structure and may add component refinements, so
/// prefer its enriched metadata and fall back to the base definition.
fn component_type_info_for_via<'a>(
    ty: &TypeExpression,
    context: &TypeContext,
    registry: &'a SignatureRegistry,
) -> Option<&'a DefinitionTypeInfo> {
    let signatures = match ty {
        TypeExpression::Command(command) => {
            let active = active_command_expression(command, context);
            vec![shape_for_command_expression(&active).signature]
        }
        TypeExpression::RefinedCommand(command) => {
            let active = active_refined_command_expression(command, context);
            vec![
                shape_for_refined_command_expression(&active).signature,
                shape_for_refined_command_base(&active).signature,
            ]
        }
        TypeExpression::Builtin { .. }
        | TypeExpression::Tuple(_)
        | TypeExpression::Set(_)
        | TypeExpression::Function(_)
        | TypeExpression::Parameter { .. } => return None,
    };
    signatures
        .iter()
        .find_map(|signature| registry.type_infos.get(signature))
}

/// Adds the component types the definition's `is … via …` clauses assign
/// (`X is \set`, etc.) to the checking context, so the definition's own body
/// (e.g. `specifies: e "in" X`) can rely on them.
fn assume_extends_via_facts(
    declares: &DeclaresSection,
    extends: Option<&ExtendsSection>,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    for clause in extends_clauses(declares, extends) {
        for fact in facts_from_extends_via(clause, context, registry) {
            context.add_fact(fact);
        }
    }
}

fn collect_using_parameter_names(using: Option<&UsingSection>) -> Vec<String> {
    using
        .map(|using| collect_declaration_parameter_names(&using.arguments))
        .unwrap_or_default()
}

fn collect_given_parameter_names(given: Option<&GivenSection>) -> Vec<String> {
    given
        .map(|given| collect_declaration_parameter_names(&given.arguments))
        .unwrap_or_default()
}

fn collect_declaration_parameter_names(statements: &[DeclarationStatement]) -> Vec<String> {
    let mut names = BTreeSet::new();
    for statement in statements {
        collect_declaration_statement_covered_symbols(statement, &mut names);
    }
    names.into_iter().collect()
}

fn collect_spec_operator_rules(
    item: &TopLevelItem,
    info: &DefinitionTypeInfo,
    registry: &mut SignatureRegistry,
) {
    if info.described.is_none() && info.defined_subject.is_none() {
        return;
    }

    for capability in capability_aliases(item) {
        let AliasKind::SpecOperator(alias) = capability.alias else {
            continue;
        };
        let mut source_subject = capability.source_subject;
        let mut source_requires_literal = capability.source_requires_literal;
        if source_subject.is_none()
            && item_declares_collection(item)
            && let Some(described) = &info.described
        {
            source_subject = Some(described.clone());
            source_requires_literal = false;
        }
        if let Some(rule) =
            spec_operator_rule_from_alias(alias, info, source_subject, source_requires_literal)
        {
            registry.spec_rules.push(rule);
        }
    }
}

fn item_declares_collection(item: &TopLevelItem) -> bool {
    matches!(
        item,
        TopLevelItem::Declares(group) if declares_target_is_collection(&group.declares.argument)
    )
}

fn collect_provided_symbol_rules(
    item: &TopLevelItem,
    info: &DefinitionTypeInfo,
    registry: &mut SignatureRegistry,
) {
    let Some(described) = info.described.as_ref() else {
        return;
    };

    for capability in capability_aliases(item) {
        let AliasKind::Expression(alias) = capability.alias else {
            continue;
        };
        let Some((key, parameters)) = provided_symbol_key_and_parameters(&alias.lhs) else {
            continue;
        };
        registry.provided_symbols.push(ProvidedSymbolRule {
            owner_signature: info.signature.clone(),
            owner_subject: described.clone(),
            source_subject: capability.source_subject,
            key,
            parameters,
            target: alias.expression.clone(),
        });
    }
}

fn collect_cast_as_rules(
    item: &TopLevelItem,
    info: &DefinitionTypeInfo,
    registry: &mut SignatureRegistry,
) {
    let Some(described) = info.described.as_ref() else {
        return;
    };
    let Some(enables) = enables_section(item) else {
        return;
    };

    for item in &enables.arguments {
        let EnablesItem::FromAs(group) = item else {
            continue;
        };
        registry.cast_as_rules.push(CastAsRule {
            owner_signature: info.signature.clone(),
            owner_subject: described.clone(),
            source_subject: primary_subject_key(&group.from.argument.subject),
            left: group.as_.argument.left.clone(),
            right: group.as_.argument.right.clone(),
        });
    }
}

fn collect_view_rules(
    item: &TopLevelItem,
    info: &DefinitionTypeInfo,
    registry: &mut SignatureRegistry,
) {
    let Some(source_subject) = info.described.as_ref().or(info.defined_subject.as_ref()) else {
        return;
    };
    let Some(enables) = enables_section(item) else {
        return;
    };

    for item in &enables.arguments {
        let EnablesItem::View(group) = item else {
            continue;
        };
        let statement = &group.as_.argument;
        let Some(view_expression) = statement.definition.clone() else {
            continue;
        };
        let Some(target @ TypeFact::Is { .. }) = facts_from_declaration_statement(statement)
            .into_iter()
            .find(|fact| matches!(fact, TypeFact::Is { .. }))
        else {
            continue;
        };
        let target_subject = fact_subject(&target).to_owned();
        registry.viewable_rules.push(ViewableRule {
            source_signature: info.signature.clone(),
            source_subject: source_subject.clone(),
            parameters: info.parameters.clone(),
            target_subject,
            view_expression,
            target,
        });
    }
}

fn collect_type_extension_rules(
    item: &TopLevelItem,
    info: &DefinitionTypeInfo,
    registry: &mut SignatureRegistry,
) {
    let Some((declares, extends)) = declares_extends_parts(item) else {
        return;
    };

    let mut facts = extends_clauses(declares, extends)
        .into_iter()
        .flat_map(facts_from_extends_clause)
        .collect::<Vec<_>>();
    if let TopLevelItem::Declares(group) = item
        && let Some(specifies) = &group.specifies
    {
        for specification in &specifies.arguments {
            collect_specifies_subtype_facts(specification, &mut facts);
        }
    }

    for fact in facts {
        let subject = match &fact {
            TypeFact::Is { subject, .. }
            | TypeFact::Spec { subject, .. }
            | TypeFact::InfixSpec { subject, .. }
            | TypeFact::RefinedIs { subject, .. }
            | TypeFact::MemberOf { subject, .. }
            | TypeFact::FunctionType { subject, .. } => subject.clone(),
        };
        registry.extension_rules.push(TypeExtensionRule {
            subtype_signature: info.signature.clone(),
            subject,
            parameters: info.parameters.clone(),
            target: fact,
        });
    }
}

fn collect_specifies_subtype_facts(item: &IsOrViaItem, facts: &mut Vec<TypeFact>) {
    match item {
        IsOrViaItem::IsVia(statement) => {
            facts.extend(facts_from_is_statement(&statement.is_statement));
        }
        IsOrViaItem::Labeled { item, .. } => collect_specifies_subtype_facts(item, facts),
        IsOrViaItem::Declaration(_) | IsOrViaItem::Have(_) => {}
    }
}

fn collect_refinement_extension_rules(
    item: &TopLevelItem,
    info: &DefinitionTypeInfo,
    registry: &mut SignatureRegistry,
) {
    let TopLevelItem::Refines(group) = item else {
        return;
    };
    let Some(specifies) = &group.specifies else {
        return;
    };
    let refines_subject = primary_subject_key(&group.refines.argument.subject);
    let specifies_subject = primary_subject_key(&specifies.argument.subject);
    // Owner-level specifications are consequences of the refined nominal type.
    // A component-level specification instead belongs to the structured type's
    // component metadata; treating it as an owner rule would substitute the
    // whole refined value for that component.
    if specifies_subject != refines_subject {
        return;
    }

    for target in refinement_extension_targets_from_refines(group, &specifies.argument) {
        registry
            .refinement_extension_rules
            .push(RefinementExtensionRule {
                subtype_signature: info.signature.clone(),
                subject: specifies_subject.clone(),
                parameters: info.parameters.clone(),
                target,
            });
    }
}

fn refinement_extension_targets_from_refines(
    group: &RefinesGroup,
    statement: &DeclarationStatement,
) -> Vec<RefinementExtensionTarget> {
    if !matches!(group.refinement_kind, Some(RefinementKind::Implicit))
        && let CommandHeader::Refined(refined_header) = &group.heading
        && let Some(DeclarationRelation::Is(TypeExpression::RefinedCommand(command))) =
            &statement.relation
        && key_for_refined_command_base(command) == key_for_refined_header_base(refined_header)
    {
        return vec![RefinementExtensionTarget::DynamicRefinedIs {
            subject: primary_subject_key(&statement.subject),
            command: command.clone(),
        }];
    }

    facts_from_declaration_statement(statement)
        .into_iter()
        .map(RefinementExtensionTarget::Fact)
        .collect()
}

fn declares_extends_parts(
    item: &TopLevelItem,
) -> Option<(&DeclaresSection, Option<&ExtendsSection>)> {
    match item {
        TopLevelItem::Declares(group) => Some((&group.declares, group.extends.as_ref())),
        _ => None,
    }
}

fn enables_section(item: &TopLevelItem) -> Option<&EnablesSection> {
    match item {
        TopLevelItem::Declares(group) => group.enables.as_ref(),
        TopLevelItem::Defines(group) => group.enables.as_ref(),
        TopLevelItem::Realizes(group) => group.enables.as_ref(),
        TopLevelItem::Refines(group) => group.enables.as_ref(),
        TopLevelItem::States(group) => group.enables.as_ref(),
        _ => None,
    }
}

fn requires_section(item: &TopLevelItem) -> Option<&RequiresSection> {
    match item {
        TopLevelItem::Declares(group) => group.requires.as_ref(),
        TopLevelItem::Defines(group) => group.requires.as_ref(),
        TopLevelItem::Realizes(group) => group.requires.as_ref(),
        TopLevelItem::Refines(group) => group.requires.as_ref(),
        TopLevelItem::States(group) => group.requires.as_ref(),
        _ => None,
    }
}

fn capability_aliases(item: &TopLevelItem) -> Vec<CapabilityAliasRef<'_>> {
    let mut result = Vec::new();
    if let Some(requires) = requires_section(item) {
        result.extend(requires.arguments.iter().filter_map(|item| match item {
            RequiresItem::Capability(group) => Some(CapabilityAliasRef {
                alias: &group.capability.argument,
                source_subject: None,
                source_requires_literal: false,
            }),
            RequiresItem::Definition(_) => None,
        }));
    }
    if let Some(enables) = enables_section(item) {
        result.extend(enables.arguments.iter().filter_map(|item| match item {
            EnablesItem::Capability(group) => Some(CapabilityAliasRef {
                alias: &group.capability.argument,
                source_subject: None,
                source_requires_literal: false,
            }),
            EnablesItem::FromCapability(group) => Some(CapabilityAliasRef {
                alias: &group.capability.argument,
                source_subject: Some(primary_subject_key(&group.from.argument.subject)),
                source_requires_literal: true,
            }),
            EnablesItem::FromAs(_) | EnablesItem::View(_) => None,
        }));
    }
    result
}

fn spec_operator_rule_from_alias(
    alias: &SpecOperatorAlias,
    info: &DefinitionTypeInfo,
    source_subject: Option<String>,
    source_requires_literal: bool,
) -> Option<SpecOperatorRule> {
    let placeholder = placeholder_pattern_name(&alias.placeholder_spec.placeholder_form)?;
    Some(SpecOperatorRule {
        owner_signature: info.signature.clone(),
        owner_is_defined_value: info.defined_subject.is_some(),
        owner_parameters: info.parameters.clone(),
        source_subject,
        source_requires_literal,
        placeholder,
        operator: alias.placeholder_spec.operator.clone(),
        target: alias.placeholder_spec.name.clone(),
        kind: alias.kind,
        target_alias: alias.target.clone(),
        substitutions: info.substitutions.clone(),
    })
}

/// Every argument expression across a command's head, tail, and paren argument
/// groups, in order.
fn command_argument_expressions(command: &CommandExpression) -> Vec<&Expression> {
    let mut arguments = Vec::new();
    for group in &command.head_args {
        arguments.extend(&group.expressions);
    }
    for part in &command.tail {
        for group in &part.args {
            arguments.extend(&group.expressions);
        }
    }
    for group in &command.paren_args {
        arguments.extend(&group.expressions);
    }
    arguments
}

/// Validate a top-level `Equivalent:` item.
///
/// Phase 1: local validation only — parameter-exactness of the `to:` commands,
/// that they agree in kind/shape/target/capabilities, and that this item's
/// `when:` is compatible with each member's requirements. It does NOT yet make
/// the members interchangeable to the type checker (that is Phase 2).
fn validate_equivalent_item(
    group: &EquivalentGroup,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let position = locator.locate_heading(&shape_for_header(&group.heading));

    // The header parameters; `to:` commands may use only these, directly.
    let header_parameters: HashSet<String> = shapes_for_header(&group.heading)
        .into_iter()
        .flat_map(|shape| shape.parameters)
        .collect();

    // Establish the `using:`/`when:` scope (this also validates their references).
    let mut context = TypeContext::default();
    declare_header_symbols_checked(
        &group.heading,
        &mut context,
        path,
        locator,
        registry,
        event_log,
    );
    assume_optional_using(
        &group.using,
        &mut context,
        path,
        locator,
        registry,
        event_log,
    );
    assume_when_clauses(
        &group.when,
        &mut context,
        path,
        locator,
        registry,
        event_log,
    );
    assume_optional_asserted_clauses(
        &group.assuming,
        &mut context,
        path,
        locator,
        registry,
        event_log,
    );

    // Collect the members, validating command-ness and parameter-exactness.
    let mut members: Vec<EquivalentMember> = Vec::new();
    for expression in &group.to.arguments {
        let Some((signature, arguments, command_context)) = equivalent_to_command_parts(expression)
        else {
            emit_error(event_log, path, position, "`to:` entries must be commands");
            continue;
        };
        let mut actuals = Some(Vec::new());
        for argument in arguments {
            match &argument.kind {
                ExpressionKind::Name(name) if header_parameters.contains(name) => {
                    if let Some(list) = actuals.as_mut() {
                        list.push(name.clone());
                    }
                }
                ExpressionKind::Name(name) => {
                    actuals = None;
                    emit_error(
                        event_log,
                        path,
                        position,
                        format!(
                            "`to:` command uses `{name}`, which is not a parameter of the `Equivalent:` header"
                        ),
                    );
                }
                _ => {
                    actuals = None;
                    emit_error(
                        event_log,
                        path,
                        position,
                        "`to:` command arguments must be header parameters used directly, not expressions",
                    );
                }
            }
        }
        members.push(EquivalentMember {
            signature,
            actuals,
            command_context,
        });
    }

    // Rule 1: every member is defined, is one of the supported kinds, and they all
    // share the same kind.
    let mut member_kind: Option<DefinitionKind> = None;
    for member in &members {
        let signature = &member.signature;
        let Some(kind) = registry.definitions.get(signature).map(|entry| entry.kind) else {
            continue; // undefined command — already reported by reference validation
        };
        if !EQUIVALENT_MEMBER_KINDS.contains(&kind) {
            emit_error(
                event_log,
                path,
                position,
                format!(
                    "`Equivalent:` `to:` items must be Declares/Defines/States/Refines, but `{signature}` is a {}",
                    kind.label()
                ),
            );
            continue;
        }
        match member_kind {
            None => member_kind = Some(kind),
            Some(first) if first == kind => {}
            Some(first) => emit_error(
                event_log,
                path,
                position,
                format!(
                    "`Equivalent:` mixes a {} (`{signature}`) with a {}; all `to:` items must be the same kind",
                    kind.label(),
                    first.label()
                ),
            ),
        }
    }

    validate_equivalent_member_agreement(
        &members,
        member_kind,
        position,
        path,
        registry,
        event_log,
    );
    validate_equivalent_when_compatibility(&members, &context, position, path, registry, event_log);
}

/// Rules 2–6: the `to:` members must agree in target shape and — depending on
/// their shared kind — in the type they define (`is`, Defines), the type they
/// extend (`extends:`, Declares), the base they refine (Refines), plus their
/// provided-capability set.
fn validate_equivalent_member_agreement(
    members: &[EquivalentMember],
    member_kind: Option<DefinitionKind>,
    position: Option<SourcePosition>,
    path: &Path,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(kind) = member_kind else {
        return; // no defined members, or a kind conflict was already reported
    };

    // Compare only the members actually defined with the shared kind; undefined
    // members and kind conflicts were already reported.
    let defined: Vec<&str> = members
        .iter()
        .filter(|member| {
            registry
                .definitions
                .get(member.signature.as_str())
                .map(|entry| entry.kind)
                == Some(kind)
        })
        .map(|member| member.signature.as_str())
        .collect();
    if defined.len() < 2 {
        return;
    }

    // Rule 2: same target shape.
    require_uniform_members(
        &defined,
        position,
        path,
        event_log,
        |signature| {
            registry
                .definition_summaries
                .get(signature)
                .map(|summary| summary.target_shape.clone())
                .unwrap_or(TargetShape::Other)
        },
        "declare targets of different shapes",
    );

    // Rules 3–5: members must share their core type identity. Which registry facts
    // express that identity, and the wording of a divergence, depend on the kind.
    let identity_divergence = match kind {
        DefinitionKind::Defines => Some("define values of different types"),
        DefinitionKind::Declares => Some("extend different types"),
        DefinitionKind::Refines => Some("refine different base types"),
        _ => None,
    };
    if let Some(divergence) = identity_divergence {
        require_uniform_members(
            &defined,
            position,
            path,
            event_log,
            |signature| member_type_identity(signature, kind, registry),
            divergence,
        );
    }

    // Rule 6: members must provide the same set of capabilities (existence only).
    require_uniform_members(
        &defined,
        position,
        path,
        event_log,
        |signature| member_capability_keys(signature, registry),
        "provide different capabilities",
    );
}

/// Emit one error (naming the two diverging members) if `key_of` is not constant
/// across `members`.
fn require_uniform_members<K: PartialEq>(
    members: &[&str],
    position: Option<SourcePosition>,
    path: &Path,
    event_log: &mut EventLog,
    key_of: impl Fn(&str) -> K,
    divergence: &str,
) {
    let Some((first, rest)) = members.split_first() else {
        return;
    };
    let first_key = key_of(first);
    for member in rest {
        if key_of(member) != first_key {
            emit_error(
                event_log,
                path,
                position,
                format!("`Equivalent:` `to:` items `{first}` and `{member}` {divergence}"),
            );
            return;
        }
    }
}

/// The set of type signatures that fix a member's core identity for rules 3–5:
/// the `is` type of a Defines, the extended type of a Declares target, or the
/// base type of a Refines. Uses only global type signatures (never definition-local
/// symbol names), so structurally identical types compare equal.
fn member_type_identity(
    signature: &str,
    kind: DefinitionKind,
    registry: &SignatureRegistry,
) -> BTreeSet<String> {
    match kind {
        DefinitionKind::Defines => registry
            .type_infos
            .get(signature)
            .map(|info| {
                let direct: BTreeSet<String> = info
                    .outputs
                    .iter()
                    .filter_map(type_fact_type_signature)
                    .collect();
                if !direct.is_empty() {
                    return direct;
                }
                // A `Defines:` written with `:= <command>` inherits its output type
                // from the right-hand side command rather than stating `is <type>`
                // directly, so resolve its inferred output facts when comparing
                // members of an `Equivalent:` item.
                defined_output_facts_for_signature(
                    signature,
                    &info.parameters,
                    &info.type_key,
                    &TypeContext::default(),
                    registry,
                )
                .iter()
                .filter_map(type_fact_type_signature)
                .collect()
            })
            .unwrap_or_default(),
        DefinitionKind::Declares => registry
            .extension_rules
            .iter()
            .filter(|rule| rule.subtype_signature == signature)
            .filter_map(|rule| type_fact_type_signature(&rule.target))
            .collect(),
        DefinitionKind::Refines => registry
            .refinement_extension_rules
            .iter()
            .filter(|rule| rule.subtype_signature == signature)
            .map(|rule| match &rule.target {
                RefinementExtensionTarget::Fact(fact) => {
                    type_fact_type_signature(fact).unwrap_or_else(|| "\\\\other".to_string())
                }
                RefinementExtensionTarget::DynamicRefinedIs { .. } => "\\\\dynamic".to_string(),
            })
            .collect(),
        _ => BTreeSet::new(),
    }
}

/// The global type signature a fact asserts its subject to be, or `None` for
/// facts that don't pin the subject to a named type.
fn type_fact_type_signature(fact: &TypeFact) -> Option<String> {
    match fact {
        TypeFact::Is { signature, .. } => Some(signature.clone()),
        TypeFact::RefinedIs { base_signature, .. } => Some(base_signature.clone()),
        _ => None,
    }
}

/// The set of capabilities a member provides (rule 6): named symbols keyed by
/// name and arity, and spec operators. Only existence is compared, per the spec.
fn member_capability_keys(signature: &str, registry: &SignatureRegistry) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for rule in &registry.provided_symbols {
        if rule.owner_signature == signature {
            keys.insert(format!("symbol {}", disambiguation_key_label(&rule.key)));
        }
    }
    for rule in &registry.spec_rules {
        if rule.owner_signature == signature {
            keys.insert(format!("operator {}", rule.operator));
        }
    }
    keys
}

fn disambiguation_key_label(key: &DisambiguationKey) -> String {
    match key {
        DisambiguationKey::BinaryOperator(operator) => format!("binop {operator}"),
        DisambiguationKey::PrefixOperator(operator) => format!("prefix {operator}"),
        DisambiguationKey::PostfixOperator(operator) => format!("postfix {operator}"),
        DisambiguationKey::Function { name, arity } => format!("fn {name}/{arity}"),
    }
}

/// The `Equivalent:`'s own `when:`/`using:` scope (captured in `context`) must
/// guarantee each member command's requirements — otherwise a member could not be
/// formed under the conditions the equivalence claims to hold. Reuses the standard
/// call-site requirement check, treating each `to:` command as a call within the
/// `Equivalent:`'s scope.
fn validate_equivalent_when_compatibility(
    members: &[EquivalentMember],
    context: &TypeContext,
    position: Option<SourcePosition>,
    path: &Path,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    for member in members {
        let Some(actuals) = &member.actuals else {
            continue; // parameter-exactness already failed; a requirement check is moot
        };
        check_command_requirements(
            &member.signature,
            actuals,
            None,
            member.command_context,
            context,
            path,
            position,
            registry,
            event_log,
        );
    }
}

/// Checks every quoted prose value in a proto group. All values inherit the
/// symbols known at this point in the enclosing structural item; declarations
/// made inside a text value remain local to that value and its named scopes.
fn check_proto_group_scoped_text(
    group: Option<&ProtoGroup>,
    context: &TypeContext,
    path: &Path,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(group) = group else {
        return;
    };
    let mut values = Vec::new();
    collect_proto_group_text_values(group, &mut values);
    for (text, row) in values {
        check_scoped_text_value(&text, row, context, path, registry, event_log);
    }
}

fn collect_proto_group_text_values(group: &ProtoGroup, values: &mut Vec<(String, usize)>) {
    for section in &group.sections {
        if let Some(text) = section
            .inline_argument
            .as_deref()
            .and_then(unquote_proto_text)
        {
            values.push((text, section.metadata.row));
        }
        for argument in &section.arguments {
            match argument {
                ProtoArgument::Text(text) => {
                    if let Some(value) = unquote_proto_text(&text.text) {
                        values.push((value, text.metadata.row));
                    }
                }
                ProtoArgument::Group(group) => collect_proto_group_text_values(group, values),
                ProtoArgument::Formulation(_) => {}
            }
        }
    }
}

fn unquote_proto_text(text: &str) -> Option<String> {
    let text = text.trim();
    if text.starts_with("\"\"\"") {
        if text.len() >= 6 && text[3..].ends_with("\"\"\"") {
            return Some(text[3..text.len() - 3].to_string());
        }
        return None;
    }
    (text.len() >= 2 && text.starts_with('"') && text.ends_with('"'))
        .then(|| unescape_quoted_text(&text[1..text.len() - 1]))
}

fn check_scoped_text_value(
    text: &str,
    source_row: usize,
    inherited: &TypeContext,
    path: &Path,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut frames = vec![ScopedTextFrame {
        name: None,
        context: inherited.clone(),
    }];
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        if let Some(code_len) = markdown_code_span_len(rest) {
            index += code_len;
            continue;
        }
        if rest.starts_with("<<") {
            let Some((closing, name, consumed)) = parse_scoped_text_marker(rest) else {
                scoped_text_error(
                    path,
                    source_row + text[..index].matches('\n').count(),
                    event_log,
                    "Malformed prose scope marker; expected `<<name>>` or `<</name>>`",
                );
                index += rest.chars().next().map(char::len_utf8).unwrap_or(1);
                continue;
            };
            if closing {
                if frames.len() == 1 {
                    scoped_text_error(
                        path,
                        source_row + text[..index].matches('\n').count(),
                        event_log,
                        format!("Unexpected prose scope closing marker `<</{name}>>`"),
                    );
                } else {
                    let expected = frames
                        .last()
                        .and_then(|frame| frame.name.as_deref())
                        .unwrap_or_default();
                    if expected != name {
                        scoped_text_error(
                            path,
                            source_row + text[..index].matches('\n').count(),
                            event_log,
                            format!(
                                "Mismatched prose scope closing marker `<</{name}>>`; expected `<</{expected}>>`"
                            ),
                        );
                    }
                    frames.pop();
                }
            } else {
                let context = frames
                    .last()
                    .map(|frame| frame.context.clone())
                    .unwrap_or_else(|| inherited.clone());
                frames.push(ScopedTextFrame {
                    name: Some(name.to_string()),
                    context,
                });
            }
            index += consumed;
            continue;
        }

        let prose_source_opens = rest.starts_with("''");
        let prose_source = if prose_source_opens {
            parse_scoped_prose_source(rest)
        } else {
            None
        };
        if let Some((prose, _labels, consumed)) = prose_source {
            let row = source_row + text[..index].matches('\n').count();
            let current_context = frames.last().map(|f| &f.context).unwrap_or(inherited);
            let prose_context = current_context.clone();
            check_scoped_text_value(prose, row, &prose_context, path, registry, event_log);
            index += consumed;
            continue;
        }
        if prose_source_opens
            && let Some(tail) = rest.strip_prefix("''")
            && let Some(quote_end) = tail.find("''")
        {
            let after_quote = &tail[quote_end + 2..];
            let trimmed = after_quote.trim_start();
            if trimmed.starts_with("[:") && !trimmed.contains(":]") {
                scoped_text_error(
                    path,
                    source_row + text[..index].matches('\n').count(),
                    event_log,
                    "Unclosed label in prose; expected `[:...:]`",
                );
            }
        }

        if let Some(ref_tail) = rest.strip_prefix("(:") {
            let row = source_row + text[..index].matches('\n').count();
            if let Some(ref_end) = ref_tail.find(":)") {
                let ref_body = &ref_tail[..ref_end];
                let current_context = frames.last().map(|f| &f.context).unwrap_or(inherited);
                for label in ref_body
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if !current_context.has_reference_label(label) {
                        scoped_text_error(
                            path,
                            row,
                            event_log,
                            format!("Unknown reference label `{label}`"),
                        );
                    }
                }
                index += 2 + ref_end + 2;
                continue;
            } else {
                scoped_text_error(
                    path,
                    row,
                    event_log,
                    "Unclosed reference label in prose; expected `(:...:)`",
                );
            }
        }

        let theorem_ref_opens = scoped_theorem_reference_opens(rest);
        let theorem_ref = if theorem_ref_opens {
            parse_scoped_theorem_reference(rest)
        } else {
            None
        };
        if let Some((source, consumed)) = theorem_ref {
            let row = source_row + text[..index].matches('\n').count();
            check_scoped_theorem_reference(source, row, path, registry, event_log);
            index += consumed;
            continue;
        }
        if theorem_ref_opens {
            scoped_text_error(
                path,
                source_row + text[..index].matches('\n').count(),
                event_log,
                "Unclosed MathLingua theorem reference",
            );
        }

        let display_fragment = scoped_text_fragment_opens(rest, true);
        let inline_fragment = scoped_text_fragment_opens(rest, false);
        let fragment = if display_fragment {
            parse_scoped_text_fragment(rest, true)
        } else if inline_fragment {
            parse_scoped_text_fragment(rest, false)
        } else {
            None
        };
        if let Some((source, consumed)) = fragment {
            let row = source_row + text[..index].matches('\n').count();
            if let Some(frame) = frames.last_mut() {
                check_scoped_text_fragment(
                    source,
                    row,
                    &mut frame.context,
                    path,
                    registry,
                    event_log,
                );
            }
            index += consumed;
            continue;
        }
        if display_fragment || inline_fragment {
            scoped_text_error(
                path,
                source_row + text[..index].matches('\n').count(),
                event_log,
                "Unclosed MathLingua prose fragment",
            );
        }

        let character = rest.chars().next().expect("non-empty text remainder");
        index += character.len_utf8();
    }

    for frame in frames.into_iter().skip(1) {
        let name = frame.name.unwrap_or_default();
        scoped_text_error(
            path,
            source_row,
            event_log,
            format!("Unclosed prose scope `<<{name}>>`; expected `<</{name}>>`"),
        );
    }
}

fn parse_scoped_text_marker(input: &str) -> Option<(bool, &str, usize)> {
    let (closing, prefix) = if input.starts_with("<</") {
        (true, "<</")
    } else {
        (false, "<<")
    };
    let tail = input.strip_prefix(prefix)?;
    let end = tail.find(">>")?;
    let name = &tail[..end];
    if name.is_empty()
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
    {
        return None;
    }
    Some((closing, name, prefix.len() + end + 2))
}

fn parse_scoped_prose_source(input: &str) -> Option<(&str, String, usize)> {
    let tail = input.strip_prefix("''")?;
    let quote_end = tail.find("''")?;
    let prose = &tail[..quote_end];
    let after_quote = &tail[quote_end + 2..];
    let trimmed = after_quote.trim_start();
    let ref_tail = trimmed.strip_prefix("[:")?;
    let ref_end = ref_tail.find(":]")?;
    let ref_body = &ref_tail[..ref_end];
    if ref_body.contains(',') {
        return None;
    }
    let label = ref_body.trim().to_string();
    if label.is_empty() {
        return None;
    }
    let consumed =
        (input.len() - after_quote.len()) + (after_quote.len() - trimmed.len()) + 2 + ref_end + 2;
    Some((prose, label, consumed))
}

fn parse_scoped_theorem_reference(input: &str) -> Option<(&str, usize)> {
    let open = "{:";
    let close = ":}";
    let tail = input.strip_prefix(open)?;
    let end = tail.find(close)?;
    Some((&tail[..end], open.len() + end + close.len()))
}

fn scoped_theorem_reference_opens(input: &str) -> bool {
    input.starts_with("{:")
}

fn check_scoped_theorem_reference(
    source: &str,
    row: usize,
    path: &Path,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let source = source.trim();
    if source.is_empty() {
        scoped_text_error(
            path,
            row,
            event_log,
            "MathLingua theorem reference cannot be empty",
        );
        return;
    }

    if !source.starts_with('\\') {
        scoped_text_error(
            path,
            row,
            event_log,
            format!("Expected `\\name` in `{{: ... :}}` but found `{source}`"),
        );
        return;
    }

    let Ok(expression) = parse_expression(source) else {
        scoped_text_error(
            path,
            row,
            event_log,
            format!("Invalid MathLingua theorem reference `{source}`"),
        );
        return;
    };

    let ExpressionKind::Command(command) = expression.kind else {
        scoped_text_error(
            path,
            row,
            event_log,
            format!("Expected `\\name` in `{{: ... :}}` but found `{source}`"),
        );
        return;
    };

    if !command.head_args.is_empty()
        || !command.tail.is_empty()
        || !command.paren_args.is_empty()
        || command.context.is_some()
    {
        scoped_text_error(
            path,
            row,
            event_log,
            format!(
                "`{{: ... :}}` must contain a bare `\\name` with no arguments, but found `{source}`"
            ),
        );
        return;
    }

    let signature = format!("\\{}", format_chain(&command.chain));
    match registry.definitions.get(&signature) {
        None => {
            scoped_text_error(
                path,
                row,
                event_log,
                format!("Undefined command signature `{signature}`"),
            );
        }
        Some(entry) => {
            if !matches!(
                entry.kind,
                DefinitionKind::Axiom | DefinitionKind::Theorem | DefinitionKind::Conjecture
            ) {
                scoped_text_error(
                    path,
                    row,
                    event_log,
                    format!(
                        "`{{: ... :}}` must reference an Axiom, Conjecture, or Theorem, but `{signature}` is a {}",
                        entry.kind.label()
                    ),
                );
            }
        }
    }
}

fn check_disallowed_theorem_like_in_math_fragment(
    shape: &SignatureShape,
    row: usize,
    path: &Path,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let resolved = resolve_definition_signature(shape, registry).ok().flatten();
    let Some(signature) = resolved else {
        return;
    };
    let Some(entry) = registry.definitions.get(signature) else {
        return;
    };
    if matches!(
        entry.kind,
        DefinitionKind::Axiom | DefinitionKind::Theorem | DefinitionKind::Conjecture
    ) {
        let article = match entry.kind {
            DefinitionKind::Axiom => "an",
            _ => "a",
        };
        scoped_text_error(
            path,
            row,
            event_log,
            format!(
                "`{signature}` is {article} {} and cannot be used in `{{. ... .}}`; use `{{: {signature} :}}` instead",
                entry.kind.label()
            ),
        );
    }
}

fn parse_scoped_text_fragment(input: &str, display: bool) -> Option<(&str, usize)> {
    let (open, close) = if display {
        ("{{.", ".}}")
    } else {
        ("{.", ".}")
    };
    let tail = input.strip_prefix(open)?;
    let end = tail.find(close)?;
    Some((&tail[..end], open.len() + end + close.len()))
}

fn scoped_text_fragment_opens(input: &str, display: bool) -> bool {
    let open = if display { "{{." } else { "{." };
    input
        .strip_prefix(open)
        // Variadic writing templates use `{...` and `{{...`; those are not
        // embedded-prose delimiters even though their first bytes overlap.
        .is_some_and(|tail| !tail.starts_with('.'))
}

fn check_scoped_text_fragment(
    source: &str,
    row: usize,
    context: &mut TypeContext,
    path: &Path,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let source = source.trim();
    if source.is_empty() {
        scoped_text_error(
            path,
            row,
            event_log,
            "MathLingua prose fragments cannot be empty",
        );
        return;
    }

    if let Ok(statement) = parse_declaration_statement(source, false)
        && (statement.relation.is_some()
            || statement.definition.is_some()
            || statement.expansion.is_some())
    {
        walk_declaration_statement(&statement, &mut |shape| {
            check_disallowed_theorem_like_in_math_fragment(shape, row, path, registry, event_log);
        });
        let mut locator = SourceLocator::for_text_fragment(source, row);
        introduce_declaration_statement_symbols(&statement, context, path, &mut locator, event_log);
        assume_declaration_statement(&statement, context, path, &mut locator, registry, event_log);
        return;
    }

    match parse_expression(source) {
        Ok(expression) => {
            walk_expression(&expression, &mut |shape| {
                check_disallowed_theorem_like_in_math_fragment(
                    shape, row, path, registry, event_log,
                );
            });
            let mut locator = SourceLocator::for_text_fragment(source, row);
            check_expression(
                &expression,
                context,
                path,
                &mut locator,
                registry,
                event_log,
            );
        }
        Err(error) => scoped_text_error(
            path,
            row,
            event_log,
            format!("Invalid MathLingua prose fragment `{source}`: {error}"),
        ),
    }
}

fn scoped_text_error(
    path: &Path,
    row: usize,
    event_log: &mut EventLog,
    message: impl Into<String>,
) {
    event_log.user_error_at_file_row(Some(ORIGIN), path.to_path_buf(), row, message);
}

fn top_level_item_references(item: &TopLevelItem) -> Option<&ReferencesSection> {
    match item {
        TopLevelItem::Disambiguates(group) => group.references.as_ref(),
        TopLevelItem::Declares(group) => group.references.as_ref(),
        TopLevelItem::Defines(group) => group.references.as_ref(),
        TopLevelItem::Realizes(group) => group.references.as_ref(),
        TopLevelItem::Refines(group) => group.references.as_ref(),
        TopLevelItem::States(group) => group.references.as_ref(),
        TopLevelItem::Axiom(group) => group.references.as_ref(),
        TopLevelItem::Theorem(group) => group.references.as_ref(),
        TopLevelItem::Conjecture(group) => group.references.as_ref(),
        TopLevelItem::Relation(group) => group.references.as_ref(),
        TopLevelItem::Equivalent(group) => group.references.as_ref(),
        TopLevelItem::Example(group) => group.references.as_ref(),
        _ => None,
    }
}

fn top_level_item_justification(item: &TopLevelItem) -> Option<&JustificationSection> {
    match item {
        TopLevelItem::Disambiguates(group) => group.justification.as_ref(),
        TopLevelItem::Declares(group) => group.justification.as_ref(),
        TopLevelItem::Defines(group) => group.justification.as_ref(),
        TopLevelItem::Realizes(group) => group.justification.as_ref(),
        TopLevelItem::Refines(group) => group.justification.as_ref(),
        TopLevelItem::States(group) => group.justification.as_ref(),
        TopLevelItem::Axiom(group) => group.justification.as_ref(),
        TopLevelItem::Theorem(group) => group.justification.as_ref(),
        TopLevelItem::Conjecture(group) => group.justification.as_ref(),
        TopLevelItem::Relation(group) => group.justification.as_ref(),
        TopLevelItem::Equivalent(group) => group.justification.as_ref(),
        TopLevelItem::Example(group) => group.justification.as_ref(),
        _ => None,
    }
}

fn markdown_code_span_len(input: &str) -> Option<usize> {
    if !input.starts_with('`') {
        return None;
    }
    let tick_count = input.bytes().take_while(|&b| b == b'`').count();
    let ticks = &input[..tick_count];
    let mut search_from = tick_count;
    while let Some(pos) = input[search_from..].find(ticks) {
        let abs_pos = search_from + pos;
        let after = abs_pos + tick_count;
        if input.as_bytes().get(after) != Some(&b'`') {
            return Some(after);
        }
        let extra = input[after..].bytes().take_while(|&b| b == b'`').count();
        search_from = after + extra;
    }
    None
}

fn collect_prose_defined_labels(text: &str, labels: &mut BTreeSet<String>) {
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        if let Some(code_len) = markdown_code_span_len(rest) {
            index += code_len;
            continue;
        }
        if rest.starts_with("''")
            && let Some((prose, label, consumed)) = parse_scoped_prose_source(rest)
        {
            labels.insert(label);
            collect_prose_defined_labels(prose, labels);
            index += consumed;
            continue;
        }
        let ch = rest.chars().next().expect("non-empty text remainder");
        index += ch.len_utf8();
    }
}

fn collect_proto_group_defined_labels(group: &ProtoGroup, labels: &mut BTreeSet<String>) {
    for section in &group.sections {
        if matches!(section.label.as_str(), "justification" | "references") {
            continue;
        }
        if let Some(text) = section
            .inline_argument
            .as_deref()
            .and_then(unquote_proto_text)
        {
            collect_prose_defined_labels(&text, labels);
        }
        for argument in &section.arguments {
            match argument {
                ProtoArgument::Text(text) => {
                    if let Some(lbl) = &text.label
                        && let Ok(header) = crate::frontend::formulation::parse_label_header(lbl)
                    {
                        labels.insert(header.parts.join("."));
                    }
                    if let Some(value) = unquote_proto_text(&text.text) {
                        collect_prose_defined_labels(&value, labels);
                    }
                }
                ProtoArgument::Formulation(form) => {
                    if let Some(lbl) = &form.label
                        && let Ok(header) = crate::frontend::formulation::parse_label_header(lbl)
                    {
                        labels.insert(header.parts.join("."));
                    }
                }
                ProtoArgument::Group(nested) => {
                    if let Some(h) = &nested.heading
                        && let Ok(header) = crate::frontend::formulation::parse_label_header(h)
                    {
                        labels.insert(header.parts.join("."));
                    }
                    collect_proto_group_defined_labels(nested, labels);
                }
            }
        }
    }
}

fn collect_defined_labels(
    item: &TopLevelItem,
    proto_group: Option<&ProtoGroup>,
) -> HashSet<String> {
    let mut labels = BTreeSet::new();
    if let Some(group) = proto_group {
        collect_proto_group_defined_labels(group, &mut labels);
    }
    collect_top_level_item_referenced_labels(item, &mut labels);
    labels.into_iter().collect()
}

fn validate_references_section(
    references: Option<&ReferencesSection>,
    defined_labels: &HashSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let Some(references) = references else {
        return;
    };
    let mut seen_labels = HashSet::new();
    for item in &references.arguments {
        if let ReferenceItem::ForEntry(for_group) = item {
            for label in &for_group.for_.arguments {
                let key = label.to_string();
                if !defined_labels.contains(&key) {
                    emit_error(
                        event_log,
                        path,
                        locator.locate_symbol(&key),
                        format!("Unknown reference label `{key}`"),
                    );
                }
                if !seen_labels.insert(key.clone()) {
                    emit_error(
                        event_log,
                        path,
                        locator.locate_symbol(&key),
                        format!("Duplicate reference label `{key}` in `References:`"),
                    );
                }
            }
        }
    }
}

fn validate_top_level_item_types(
    item: &TopLevelItem,
    proto_group: Option<&ProtoGroup>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    locator.begin_item();
    anchor_top_level_item(item, locator);
    validate_local_specification_scopes(item, path, locator, event_log);

    let defined_labels = collect_defined_labels(item, proto_group);
    validate_references_section(
        top_level_item_references(item),
        &defined_labels,
        path,
        locator,
        event_log,
    );
    let mut base_context = TypeContext::default();
    base_context.set_reference_labels(defined_labels);
    base_context.set_justifications(build_justification_map(
        &top_level_item_justification(item).cloned(),
    ));

    match item {
        TopLevelItem::Disambiguates(group) => {
            validate_disambiguates(group, path, locator, registry, event_log);
            check_proto_group_scoped_text(
                proto_group,
                &base_context,
                path,
                registry,
                event_log,
            );
        }
        TopLevelItem::Declares(group) => {
            let mut context = base_context.clone();
            context.set_justifications(build_justification_map(&group.justification));
            validate_spec_infix_declares_header(
                &group.heading,
                &group.declares.argument,
                path,
                locator,
                event_log,
            );
            declare_header_symbols_checked(
                &group.heading,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            declare_declares_target_checked(
                &group.heading,
                &group.declares.argument,
                &mut context,
                path,
                locator,
                event_log,
            );
            assume_described_type(&group.heading, &group.declares.argument, &mut context);
            assume_optional_using(
                &group.using,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            let when_parameters = declares_when_parameters_from_usage(group);
            validate_when_section(&group.when, &when_parameters, path, locator, event_log);
            assume_when_clauses(
                &group.when,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            assume_destructured_parameter_components(&group.heading, &mut context, registry);
            assume_optional_asserted_clauses(
                &group.assuming,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            assume_extends_via_facts(
                &group.declares,
                group.extends.as_ref(),
                &mut context,
                registry,
            );
            assume_optional_declares_specifies(
                &group.specifies,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            assume_declares_function_type(
                &group.declares.argument,
                &group.specifies,
                &mut context,
            );
            validate_declares_justification_usage(group, path, locator, event_log);
            // The target and its `extends:` clauses are checked here, rather
            // than where the target's symbols are declared, because the type a
            // definition extends may name symbols that only `using:`/`when:`
            // and the `via` facts bring into scope — as in `Declares: x "in" X`
            // under `when: M is \magma`.
            check_declares_target(
                &group.declares,
                &context,
                path,
                locator,
                registry,
                event_log,
            );
            check_optional_extends(
                &group.extends,
                &context,
                path,
                locator,
                registry,
                event_log,
            );
            validate_declares_target_symbol_specifications(
                group, &context, path, locator, registry, event_log,
            );
            validate_optional_requires(
                &group.requires,
                &context,
                Some(&shapes_for_header(&group.heading)),
                Some(&described_target_subject_key(&group.declares.argument)),
                path,
                locator,
                registry,
                event_log,
            );
            validate_optional_enables(
                &group.enables,
                &context,
                &shapes_for_header(&group.heading),
                &described_target_subject_key(&group.declares.argument),
                path,
                locator,
                registry,
                event_log,
            );
            check_optional_clauses(
                &group.satisfies,
                &context,
                path,
                locator,
                registry,
                event_log,
            );
            check_proto_group_scoped_text(proto_group, &context, path, registry, event_log);
        }
        TopLevelItem::Defines(group) => {
            let mut context = base_context.clone();
            declare_header_symbols_checked(
                &group.heading,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            declare_defines_target_checked(
                &group.heading,
                &group.defines.argument,
                &mut context,
                path,
                locator,
                event_log,
            );
            assume_optional_using(
                &group.using,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            validate_when_section(
                &group.when,
                &header_when_parameters(&group.heading),
                path,
                locator,
                event_log,
            );
            assume_when_clauses(
                &group.when,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            assume_destructured_parameter_components(&group.heading, &mut context, registry);
            assume_optional_asserted_clauses(
                &group.assuming,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            complete_introduced_declaration_statement(
                &group.defines.argument,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            assume_destructured_declaration_components(
                &group.defines.argument,
                &mut context,
                registry,
            );
            assume_optional_specifies(
                &group.specifies,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            validate_defines_target_symbol_specifications(
                group, path, locator, registry, event_log,
            );
            validate_defines_specifies_items(group, path, locator, event_log);
            validate_optional_enables(
                &group.enables,
                &context,
                &shapes_for_header(&group.heading),
                &primary_subject_key(&group.defines.argument.subject),
                path,
                locator,
                registry,
                event_log,
            );
            validate_optional_requires(
                &group.requires,
                &context,
                None,
                None,
                path,
                locator,
                registry,
                event_log,
            );
            assume_optional_expresses(
                &group.expresses,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            check_proto_group_scoped_text(proto_group, &context, path, registry, event_log);
        }
        TopLevelItem::Realizes(group) => {
            let mut context = base_context.clone();
            declare_header_symbols_checked(
                &group.heading,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            declare_defines_target_checked(
                &group.heading,
                &group.realizes.argument,
                &mut context,
                path,
                locator,
                event_log,
            );
            assume_optional_using(
                &group.using,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            validate_when_section(
                &group.when,
                &header_when_parameters(&group.heading),
                path,
                locator,
                event_log,
            );
            assume_when_clauses(
                &group.when,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            assume_destructured_parameter_components(&group.heading, &mut context, registry);
            assume_optional_asserted_clauses(
                &group.assuming,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            assume_realized_declaration_components(group, &mut context, registry);
            assume_optional_specifies(
                &group.specifies,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            validate_realizes_target(group, path, locator, registry, event_log);
            validate_concrete_specifies_items(
                &group.specifies,
                &group.expresses,
                "leave it abstract in the declaration this realizes",
                path,
                locator,
                event_log,
            );
            validate_optional_enables(
                &group.enables,
                &context,
                &shapes_for_header(&group.heading),
                &primary_subject_key(&group.realizes.argument.subject),
                path,
                locator,
                registry,
                event_log,
            );
            validate_optional_requires(
                &group.requires,
                &context,
                None,
                None,
                path,
                locator,
                registry,
                event_log,
            );
            assume_optional_expresses(
                &group.expresses,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            check_proto_group_scoped_text(proto_group, &context, path, registry, event_log);
        }
        TopLevelItem::Refines(group) => {
            let mut context = base_context.clone();
            declare_header_symbols_checked(
                &group.heading,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            declare_refines_target_checked(
                &group.heading,
                &group.refines.argument,
                &mut context,
                path,
                locator,
                event_log,
            );
            validate_refines_target(group, path, locator, registry, event_log);
            validate_refined_spec_infix_header(group, path, locator, event_log);
            assume_optional_using(
                &group.using,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            validate_when_section(
                &group.when,
                &refines_when_parameters_from_usage(group),
                path,
                locator,
                event_log,
            );
            assume_when_clauses(
                &group.when,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            assume_refines_base_type(&group.heading, &group.refines.argument, &mut context);
            assume_refines_destructured_components(
                &group.heading,
                &group.refines.argument,
                &mut context,
                registry,
            );
            assume_optional_asserted_clauses(
                &group.assuming,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            complete_introduced_declaration_statement(
                &group.refines.argument,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            if group.specifies.is_some() {
                check_refines_specifies(group, &context, path, locator, registry, event_log);
            }
            check_refines_marker(group, path, locator, registry, event_log);
            validate_refines_target_symbol_specifications(
                group, path, locator, registry, event_log,
            );
            validate_optional_enables(
                &group.enables,
                &context,
                &shapes_for_header(&group.heading),
                &primary_subject_key(&group.refines.argument.subject),
                path,
                locator,
                registry,
                event_log,
            );
            validate_optional_requires(
                &group.requires,
                &context,
                None,
                None,
                path,
                locator,
                registry,
                event_log,
            );
            check_optional_clauses(
                &group.satisfies,
                &context,
                path,
                locator,
                registry,
                event_log,
            );
            check_proto_group_scoped_text(proto_group, &context, path, registry, event_log);
        }
        TopLevelItem::States(group) => {
            let mut context = base_context.clone();
            declare_header_symbols_checked(
                &group.heading,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            assume_optional_using(
                &group.using,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            validate_when_section(
                &group.when,
                &header_when_parameters(&group.heading),
                path,
                locator,
                event_log,
            );
            assume_when_clauses(
                &group.when,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            assume_optional_asserted_clauses(
                &group.assuming,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            reject_specification_clauses(&group.that.arguments, path, locator, event_log);
            for clause in &group.that.arguments {
                check_clause(clause, &context, path, locator, registry, event_log);
            }
            validate_optional_enables(
                &group.enables,
                &context,
                &shapes_for_header(&group.heading),
                "",
                path,
                locator,
                registry,
                event_log,
            );
            validate_optional_requires(
                &group.requires,
                &context,
                None,
                None,
                path,
                locator,
                registry,
                event_log,
            );
            check_proto_group_scoped_text(proto_group, &context, path, registry, event_log);
        }
        TopLevelItem::Axiom(group) => validate_theorem_like(
            TheoremLikeSections::new(
                group.heading.as_ref(),
                group.given.as_ref(),
                group.where_.as_ref(),
                &group.then,
                group.iff.as_ref(),
                group.aliases.as_ref(),
                proto_group,
            ),
            &base_context,
            path,
            locator,
            registry,
            event_log,
        ),
        TopLevelItem::Theorem(group) => validate_theorem_like(
            TheoremLikeSections::new(
                group.heading.as_ref(),
                group.given.as_ref(),
                group.where_.as_ref(),
                &group.then,
                group.iff.as_ref(),
                group.aliases.as_ref(),
                proto_group,
            ),
            &base_context,
            path,
            locator,
            registry,
            event_log,
        ),
        TopLevelItem::Conjecture(group) => validate_theorem_like(
            TheoremLikeSections::new(
                group.heading.as_ref(),
                group.given.as_ref(),
                group.where_.as_ref(),
                &group.then,
                group.iff.as_ref(),
                group.aliases.as_ref(),
                proto_group,
            ),
            &base_context,
            path,
            locator,
            registry,
            event_log,
        ),
        TopLevelItem::Example(group) => {
            let mut context = base_context.clone();
            context.set_justifications(build_justification_map(&group.justification));
            if let Some(heading) = &group.heading {
                declare_header_symbols_checked(
                    heading,
                    &mut context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
            }
            for item in &group.example.arguments {
                if let ExampleItem::Clause(clause) = item {
                    check_clause(clause, &context, path, locator, registry, event_log);
                }
            }
            check_proto_group_scoped_text(proto_group, &context, path, registry, event_log);
        }
        TopLevelItem::Equivalent(group) => {
            validate_equivalent_item(group, path, locator, registry, event_log);
            check_proto_group_scoped_text(
                proto_group,
                &base_context,
                path,
                registry,
                event_log,
            );
        }
        TopLevelItem::Relation(group) => {
            // Assume the `using:` declarations and the two relation endpoints
            // (introducing subjects and facts for declarations) and the `when:`
            // specs, then check the `specifies:` statement against that scope.
            // Like a theorem, the statement is checked for valid symbols and
            // references, not proven.
            let mut context = base_context.clone();
            assume_optional_using(
                &group.using,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            let (first, second) = group.endpoints.subjects();
            assume_relation_subject(first, &mut context, path, locator, registry, event_log);
            assume_relation_subject(second, &mut context, path, locator, registry, event_log);
            assume_when_clauses(
                &group.when,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            assume_optional_asserted_clauses(
                &group.assuming,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
            // Only a statement `specifies:` is checked; a prose `Text` description is not.
            if let Some(RelationSpecifies::Statement(clause)) =
                group.specifies.as_ref().map(|specifies| &specifies.argument)
            {
                check_clause(clause, &context, path, locator, registry, event_log);
            }
            check_proto_group_scoped_text(proto_group, &context, path, registry, event_log);
        }
        TopLevelItem::Specify(_)
        | TopLevelItem::Title(_)
        | TopLevelItem::SectionTitle(_)
        | TopLevelItem::SubsectionTitle(_)
        | TopLevelItem::Text(_)
        | TopLevelItem::Writing(_)
        | TopLevelItem::Person(_)
        | TopLevelItem::Resource(_)
        // A `Topic:` only names a documentation topic (heading, prose, optional
        // parent, optional rendering override); there is nothing to type-check.
        | TopLevelItem::Topic(_) => check_proto_group_scoped_text(
            proto_group,
            &base_context,
            path,
            registry,
            event_log,
        ),
    }
}

/// Enforces the one-definition-or-specification rule within every local list:
/// a subject may have exactly one `is`, quoted spec, spec-infix spec, or `:=`.
/// Inherited facts live outside the list and are deliberately not considered,
/// so a subtype remains free to strengthen an inherited type with a refinement.
fn validate_local_specification_scopes(
    item: &TopLevelItem,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    match item {
        TopLevelItem::Disambiguates(group) => {
            for branch in &group.branches {
                validate_clause_scope(&branch.when.arguments, "when:", path, locator, event_log);
            }
        }
        TopLevelItem::Declares(group) => {
            validate_optional_declaration_scope(
                group.using.as_ref().map(|section| &section.arguments[..]),
                "using:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.when.as_ref().map(|section| &section.arguments[..]),
                "when:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.assuming.as_ref().map(|section| &section.arguments[..]),
                "assuming:",
                path,
                locator,
                event_log,
            );
            validate_is_or_via_scope(
                match &group.declares.argument {
                    DeclaresTarget::Declaration(statement) => Some(statement),
                    DeclaresTarget::Form(_) => None,
                },
                &group.specifies,
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group
                    .satisfies
                    .as_ref()
                    .map(|section| &section.arguments[..]),
                "satisfies:",
                path,
                locator,
                event_log,
            );
        }
        TopLevelItem::Defines(group) => {
            validate_declaration_scope(
                std::slice::from_ref(&group.defines.argument),
                "Defines:",
                path,
                locator,
                event_log,
            );
            validate_optional_declaration_scope(
                group.using.as_ref().map(|section| &section.arguments[..]),
                "using:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.when.as_ref().map(|section| &section.arguments[..]),
                "when:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.assuming.as_ref().map(|section| &section.arguments[..]),
                "assuming:",
                path,
                locator,
                event_log,
            );
            validate_defines_specifies_scope(
                &group.defines.argument,
                &group.specifies,
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group
                    .expresses
                    .as_ref()
                    .map(|section| &section.arguments[..]),
                "expresses:",
                path,
                locator,
                event_log,
            );
        }
        TopLevelItem::Realizes(group) => {
            validate_declaration_scope(
                std::slice::from_ref(&group.realizes.argument),
                "Realizes:",
                path,
                locator,
                event_log,
            );
            validate_optional_declaration_scope(
                group.using.as_ref().map(|section| &section.arguments[..]),
                "using:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.when.as_ref().map(|section| &section.arguments[..]),
                "when:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.assuming.as_ref().map(|section| &section.arguments[..]),
                "assuming:",
                path,
                locator,
                event_log,
            );
            validate_defines_specifies_scope(
                &group.realizes.argument,
                &group.specifies,
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group
                    .expresses
                    .as_ref()
                    .map(|section| &section.arguments[..]),
                "expresses:",
                path,
                locator,
                event_log,
            );
        }
        TopLevelItem::Refines(group) => {
            validate_declaration_scope(
                std::slice::from_ref(&group.refines.argument),
                "Refines:",
                path,
                locator,
                event_log,
            );
            validate_optional_declaration_scope(
                group.using.as_ref().map(|section| &section.arguments[..]),
                "using:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.when.as_ref().map(|section| &section.arguments[..]),
                "when:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.assuming.as_ref().map(|section| &section.arguments[..]),
                "assuming:",
                path,
                locator,
                event_log,
            );
            if let Some(specifies) = &group.specifies {
                validate_declaration_scope(
                    &[&group.refines.argument, &specifies.argument],
                    "specifies:",
                    path,
                    locator,
                    event_log,
                );
            }
            validate_optional_clause_scope(
                group
                    .satisfies
                    .as_ref()
                    .map(|section| &section.arguments[..]),
                "satisfies:",
                path,
                locator,
                event_log,
            );
        }
        TopLevelItem::States(group) => {
            validate_optional_declaration_scope(
                group.using.as_ref().map(|section| &section.arguments[..]),
                "using:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.when.as_ref().map(|section| &section.arguments[..]),
                "when:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.assuming.as_ref().map(|section| &section.arguments[..]),
                "assuming:",
                path,
                locator,
                event_log,
            );
            validate_clause_scope(&group.that.arguments, "that:", path, locator, event_log);
        }
        TopLevelItem::Axiom(group) => validate_theorem_like_specification_scopes(
            group.given.as_ref(),
            group.where_.as_ref(),
            &group.then,
            group.iff.as_ref(),
            path,
            locator,
            event_log,
        ),
        TopLevelItem::Theorem(group) => validate_theorem_like_specification_scopes(
            group.given.as_ref(),
            group.where_.as_ref(),
            &group.then,
            group.iff.as_ref(),
            path,
            locator,
            event_log,
        ),
        TopLevelItem::Conjecture(group) => validate_theorem_like_specification_scopes(
            group.given.as_ref(),
            group.where_.as_ref(),
            &group.then,
            group.iff.as_ref(),
            path,
            locator,
            event_log,
        ),
        TopLevelItem::Example(group) => {
            let clauses = group
                .example
                .arguments
                .iter()
                .filter_map(|item| match item {
                    ExampleItem::Clause(clause) => Some(clause.clone()),
                    ExampleItem::Text(_) => None,
                })
                .collect::<Vec<_>>();
            validate_clause_scope(&clauses, "Example:", path, locator, event_log);
        }
        TopLevelItem::Equivalent(group) => {
            validate_optional_declaration_scope(
                group.using.as_ref().map(|section| &section.arguments[..]),
                "using:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.when.as_ref().map(|section| &section.arguments[..]),
                "when:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.assuming.as_ref().map(|section| &section.arguments[..]),
                "assuming:",
                path,
                locator,
                event_log,
            );
        }
        TopLevelItem::Relation(group) => {
            validate_optional_declaration_scope(
                group.using.as_ref().map(|section| &section.arguments[..]),
                "using:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.when.as_ref().map(|section| &section.arguments[..]),
                "when:",
                path,
                locator,
                event_log,
            );
            validate_optional_clause_scope(
                group.assuming.as_ref().map(|section| &section.arguments[..]),
                "assuming:",
                path,
                locator,
                event_log,
            );
            if let Some(specifies) = &group.specifies
                && let RelationSpecifies::Statement(clause) = &specifies.argument
            {
                validate_clause_scope(
                    std::slice::from_ref(clause.as_ref()),
                    "specifies:",
                    path,
                    locator,
                    event_log,
                );
            }
        }
        TopLevelItem::Title(_)
        | TopLevelItem::SectionTitle(_)
        | TopLevelItem::SubsectionTitle(_)
        | TopLevelItem::Text(_)
        | TopLevelItem::Writing(_)
        | TopLevelItem::Person(_)
        | TopLevelItem::Resource(_)
        | TopLevelItem::Specify(_)
        | TopLevelItem::Topic(_) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_theorem_like_specification_scopes(
    given: Option<&GivenSection>,
    where_: Option<&WhereSection>,
    then: &ThenSection,
    iff: Option<&IffSection>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    validate_optional_declaration_scope(
        given.map(|section| &section.arguments[..]),
        "given:",
        path,
        locator,
        event_log,
    );
    validate_optional_clause_scope(
        where_.map(|section| &section.arguments[..]),
        "where:",
        path,
        locator,
        event_log,
    );
    validate_clause_scope(&then.arguments, "then:", path, locator, event_log);
    validate_optional_clause_scope(
        iff.map(|section| &section.arguments[..]),
        "iff:",
        path,
        locator,
        event_log,
    );
}

fn validate_optional_declaration_scope(
    statements: Option<&[DeclarationStatement]>,
    label: &str,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    if let Some(statements) = statements {
        validate_declaration_scope(statements, label, path, locator, event_log);
    }
}

fn validate_optional_clause_scope(
    clauses: Option<&[Clause]>,
    label: &str,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    if let Some(clauses) = clauses {
        validate_clause_scope(clauses, label, path, locator, event_log);
    }
}

fn validate_is_or_via_scope(
    target: Option<&DeclarationStatement>,
    specifies: &Option<DeclaresSpecifiesSection>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let mut statements = target.into_iter().collect::<Vec<_>>();
    if let Some(specifies) = specifies {
        for item in &specifies.arguments {
            collect_direct_specifies_declarations(item, &mut statements);
        }
    }
    validate_declaration_scope(&statements, "specifies:", path, locator, event_log);
    if let Some(specifies) = specifies {
        for item in &specifies.arguments {
            validate_nested_is_or_via_scopes(item, path, locator, event_log);
        }
    }
}

fn validate_defines_specifies_scope(
    target: &DeclarationStatement,
    specifies: &Option<DefinesSpecifiesSection>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let mut statements = vec![target];
    if let Some(specifies) = specifies {
        for item in &specifies.arguments {
            collect_direct_specifies_declarations(item, &mut statements);
        }
    }
    validate_declaration_scope(&statements, "specifies:", path, locator, event_log);
    if let Some(specifies) = specifies {
        for item in &specifies.arguments {
            validate_nested_is_or_via_scopes(item, path, locator, event_log);
        }
    }
}

fn collect_direct_specifies_declarations<'a>(
    item: &'a IsOrViaItem,
    statements: &mut Vec<&'a DeclarationStatement>,
) {
    match item {
        IsOrViaItem::Declaration(statement) => statements.push(statement),
        IsOrViaItem::Labeled { item, .. } => {
            collect_direct_specifies_declarations(item, statements)
        }
        // `is ... via ...` intentionally permits several subtype views over
        // different tuple slices; their overlap rules are validated separately.
        IsOrViaItem::IsVia(_) | IsOrViaItem::Have(_) => {}
    }
}

fn validate_nested_is_or_via_scopes(
    item: &IsOrViaItem,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    match item {
        IsOrViaItem::Have(group) => validate_have_group_scopes(group, path, locator, event_log),
        IsOrViaItem::Labeled { item, .. } => {
            validate_nested_is_or_via_scopes(item, path, locator, event_log)
        }
        IsOrViaItem::IsVia(_) | IsOrViaItem::Declaration(_) => {}
    }
}

fn validate_have_group_scopes(
    group: &HaveGroup,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    validate_clause_scope(&group.have.arguments, "have:", path, locator, event_log);
    validate_optional_clause_scope(
        group
            .asserting
            .as_ref()
            .map(|section| &section.arguments[..]),
        "asserting:",
        path,
        locator,
        event_log,
    );
    if let Some(section) = &group.because {
        let clauses: Vec<Clause> = section
            .arguments
            .iter()
            .filter_map(|item| match item {
                BecauseItem::Clause(clause) => Some(clause.clone()),
                BecauseItem::Text(_) => None,
            })
            .collect();
        validate_optional_clause_scope(Some(&clauses), "because:", path, locator, event_log);
    }
}

fn validate_declaration_scope<T: std::borrow::Borrow<DeclarationStatement>>(
    statements: &[T],
    label: &str,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let mut first = HashMap::<String, &'static str>::new();
    for statement in statements {
        let statement = statement.borrow();
        // A relation attached to the same `:=` declaration is its type
        // annotation, not a second list item. What is forbidden is specifying
        // that subject again elsewhere in this scope.
        let kind = if statement.definition.is_some() {
            Some(":=")
        } else {
            match &statement.relation {
                Some(DeclarationRelation::Is(_)) => Some("is"),
                Some(DeclarationRelation::Spec { .. }) => Some("quoted specification"),
                Some(DeclarationRelation::InfixSpec { .. }) => Some("spec-infix specification"),
                None => None,
            }
        };
        if let Some(kind) = kind {
            record_local_specification(
                statement, kind, label, &mut first, path, locator, event_log,
            );
        }
    }
}

fn record_local_specification(
    statement: &DeclarationStatement,
    kind: &'static str,
    label: &str,
    first: &mut HashMap<String, &'static str>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    for subject in declaration_subject_keys(statement) {
        let Some(previous) = first.get(&subject) else {
            first.insert(subject, kind);
            continue;
        };
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&subject),
            format!(
                "Subject `{subject}` is specified more than once in the same `{label}` scope (`{previous}` and `{kind}`); choose exactly one of `is`, a quoted specification, a spec-infix specification, or `:=`"
            ),
        );
    }
}

fn validate_clause_scope(
    clauses: &[Clause],
    label: &str,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let mut statements = Vec::new();
    for clause in clauses {
        collect_conjunctive_declarations(clause, &mut statements);
    }
    validate_declaration_scope(&statements, label, path, locator, event_log);
    for clause in clauses {
        validate_nested_clause_scopes(clause, path, locator, event_log);
    }
}

fn collect_conjunctive_declarations<'a>(
    clause: &'a Clause,
    statements: &mut Vec<&'a DeclarationStatement>,
) {
    match clause {
        Clause::Declaration(statement) => statements.push(statement),
        Clause::AllOf(group) => {
            for clause in &group.all_of.arguments {
                collect_conjunctive_declarations(clause, statements);
            }
        }
        Clause::Equivalently(group) => {
            for clause in &group.equivalently.arguments {
                collect_conjunctive_declarations(clause, statements);
            }
        }
        _ => {}
    }
}

fn validate_nested_clause_scopes(
    clause: &Clause,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    match clause {
        Clause::Not(group) => validate_clause_scope(
            std::slice::from_ref(group.not.argument.as_ref()),
            "not:",
            path,
            locator,
            event_log,
        ),
        Clause::AllOf(group) => {
            for clause in &group.all_of.arguments {
                validate_nested_clause_scopes(clause, path, locator, event_log);
            }
        }
        Clause::Equivalently(group) => {
            for clause in &group.equivalently.arguments {
                validate_nested_clause_scopes(clause, path, locator, event_log);
            }
        }
        Clause::AnyOf(group) => {
            for clause in &group.any_of.arguments {
                validate_clause_scope(
                    std::slice::from_ref(clause),
                    "anyOf:",
                    path,
                    locator,
                    event_log,
                );
            }
        }
        Clause::OneOf(group) => {
            for clause in &group.one_of.arguments {
                validate_clause_scope(
                    std::slice::from_ref(clause),
                    "oneOf:",
                    path,
                    locator,
                    event_log,
                );
            }
        }
        Clause::Exists(group) => {
            let statements = group
                .exists
                .arguments
                .iter()
                .map(|item| match item {
                    BindingOrSpec::Declaration(statement) => statement,
                })
                .collect::<Vec<_>>();
            validate_declaration_scope(&statements, "exists:", path, locator, event_log);
            validate_optional_clause_scope(
                group
                    .such_that
                    .as_ref()
                    .map(|section| &section.arguments[..]),
                "suchThat:",
                path,
                locator,
                event_log,
            );
        }
        Clause::ExistsUnique(group) => {
            let statements = group
                .exists_unique
                .arguments
                .iter()
                .map(|item| match item {
                    BindingOrSpec::Declaration(statement) => statement,
                })
                .collect::<Vec<_>>();
            validate_declaration_scope(&statements, "existsUnique:", path, locator, event_log);
            validate_optional_clause_scope(
                group
                    .such_that
                    .as_ref()
                    .map(|section| &section.arguments[..]),
                "suchThat:",
                path,
                locator,
                event_log,
            );
        }
        Clause::ForAll(group) => {
            let statements = group
                .for_all
                .arguments
                .iter()
                .map(|item| match item {
                    BindingOrSpec::Declaration(statement) => statement,
                })
                .collect::<Vec<_>>();
            validate_declaration_scope(&statements, "forAll:", path, locator, event_log);
            validate_optional_clause_scope(
                group.where_.as_ref().map(|section| &section.arguments[..]),
                "where:",
                path,
                locator,
                event_log,
            );
            validate_clause_scope(&group.then.arguments, "then:", path, locator, event_log);
        }
        Clause::Let(group) => {
            let statements = group
                .let_
                .arguments
                .iter()
                .map(|item| match item {
                    BindingOrSpec::Declaration(statement) => statement,
                })
                .collect::<Vec<_>>();
            validate_declaration_scope(&statements, "let:", path, locator, event_log);
            validate_optional_clause_scope(
                group.where_.as_ref().map(|section| &section.arguments[..]),
                "where:",
                path,
                locator,
                event_log,
            );
            validate_clause_scope(&group.then.arguments, "then:", path, locator, event_log);
        }
        Clause::If(group) => {
            validate_clause_scope(&group.if_.arguments, "if:", path, locator, event_log);
            validate_clause_scope(&group.then.arguments, "then:", path, locator, event_log);
        }
        Clause::Iff(group) => {
            validate_clause_scope(&group.iff.arguments, "iff:", path, locator, event_log);
            validate_clause_scope(&group.then.arguments, "then:", path, locator, event_log);
        }
        Clause::Piecewise(group) => {
            validate_clause_scope(&group.if_.arguments, "if:", path, locator, event_log);
            validate_clause_scope(&group.then.arguments, "then:", path, locator, event_log);
            for branch in &group.else_if {
                validate_clause_scope(
                    &branch.else_if.arguments,
                    "else_if:",
                    path,
                    locator,
                    event_log,
                );
                validate_clause_scope(&branch.then.arguments, "then:", path, locator, event_log);
            }
            validate_optional_clause_scope(
                group.else_.as_ref().map(|section| &section.arguments[..]),
                "else:",
                path,
                locator,
                event_log,
            );
        }
        Clause::Have(group) => {
            validate_have_group_scopes(group, path, locator, event_log);
        }
        Clause::Declaration(_) | Clause::Expression(_) => {}
    }
}

fn anchor_top_level_item(item: &TopLevelItem, locator: &mut SourceLocator<'_>) {
    let heading = match item {
        TopLevelItem::Declares(group) => Some(&group.heading),
        TopLevelItem::Defines(group) => Some(&group.heading),
        TopLevelItem::Realizes(group) => Some(&group.heading),
        TopLevelItem::Refines(group) => Some(&group.heading),
        TopLevelItem::States(group) => Some(&group.heading),
        TopLevelItem::Axiom(group) => group.heading.as_ref(),
        TopLevelItem::Theorem(group) => group.heading.as_ref(),
        TopLevelItem::Conjecture(group) => group.heading.as_ref(),
        TopLevelItem::Example(group) => group.heading.as_ref(),
        TopLevelItem::Equivalent(group) => Some(&group.heading),
        _ => None,
    };

    if let Some(heading) = heading {
        locator.anchor_item_heading(&shape_for_header(heading));
    }
}

fn check_refines_specifies(
    group: &RefinesGroup,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(specifies) = &group.specifies else {
        return;
    };
    let refines_subject = primary_subject_key(&group.refines.argument.subject);
    let specifies_subject = primary_subject_key(&specifies.argument.subject);
    let specifies_component = context
        .destructured_components_of(&refines_subject)
        .is_some_and(|components| components.contains(&specifies_subject));
    if specifies_subject != refines_subject && !specifies_component {
        emit_error(
            event_log,
            path,
            locator.locate_heading(&shape_for_header(&group.heading)),
            "The `specifies:` subject must match the `Refines:` subject or one of its destructured components",
        );
    }

    if specifies_component {
        check_declaration_statement(
            &specifies.argument,
            context,
            path,
            locator,
            registry,
            event_log,
        );
        validate_refined_component_specification(
            &specifies.argument,
            context,
            path,
            locator,
            event_log,
        );
        return;
    }

    if let CommandHeader::Refined(refined_header) = &group.heading
        && group.refinement_kind.is_none()
        && let Some(DeclarationRelation::Is(TypeExpression::RefinedCommand(command))) =
            &specifies.argument.relation
    {
        let expected_base = key_for_refined_header_base(refined_header);
        let actual_base = key_for_refined_command_base(command);
        if actual_base != expected_base {
            emit_error(
                event_log,
                path,
                locator.locate_heading(&shape_for_header(&group.heading)),
                format!(
                    "`specifies:` in `Refines:` must use the exact base type `{expected_base}` from the `Refines:` heading (found `{actual_base}`)"
                ),
            );
        }
    }

    check_declaration_statement(
        &specifies.argument,
        context,
        path,
        locator,
        registry,
        event_log,
    );
}

/// A `Refines:` component specification may only add adjective refinements to
/// the component's inherited type. It cannot replace that underlying type.
fn validate_refined_component_specification(
    statement: &DeclarationStatement,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let subject = primary_subject_key(&statement.subject);
    let added = facts_from_declaration_statement_in_context(statement, context);
    let inherited = context
        .facts
        .iter()
        .filter(|fact| fact_subject(fact) == subject)
        .map(|fact| context.normalize_fact(fact))
        .collect::<Vec<_>>();

    let additive = added.iter().any(|added| {
        matches!(added, TypeFact::RefinedIs { .. })
            && inherited
                .iter()
                .any(|base| merge_additive_type_facts(base, added).is_some())
    });
    if additive {
        return;
    }

    let detail = if inherited.is_empty() {
        format!("component `{subject}` has no inherited type to refine")
    } else {
        format!(
            "component `{subject}` inherits `{}`",
            inherited
                .iter()
                .map(format_fact)
                .collect::<Vec<_>>()
                .join("` and `")
        )
    };
    emit_error(
        event_log,
        path,
        locator.locate_symbol(&subject),
        format!(
            "A component `specifies:` in `Refines:` must add a refinement without changing the underlying type; {detail}"
        ),
    );
}

/// The base type signature (`\group`) of a refined command heading such as
/// `[\(finite)::group]`.
fn refined_command_header_base_signature(command: &RefinedCommandHeader) -> String {
    format!("\\{}", format_refined_tail(&command.refined_tail))
}

/// The `::`-joined adjective chains of a refined command heading, e.g.
/// `\(finite)::group` -> `finite`, `\(injective, surjective)::function` ->
/// `injective::surjective`.
fn refined_command_header_adjective_key(command: &RefinedCommandHeader) -> String {
    command
        .parts
        .iter()
        .map(|part| format_chain(&part.chain))
        .collect::<Vec<_>>()
        .join("::")
}

/// The `::`-joined adjective chains of a refined command expression (the form of
/// a `Refines:` `specifies:` target), rendered the same way as
/// [`refined_command_header_adjective_key`] so the two can be compared.
fn refined_command_expression_adjective_key(command: &RefinedCommandExpression) -> String {
    command
        .parts
        .iter()
        .map(|part| format_chain(&part.chain))
        .collect::<Vec<_>>()
        .join("::")
}

/// The type signature a subtype's `extends:` rule points at (the supertype), for
/// the fact kinds an `extends:` clause can produce.
fn extension_rule_supertype_signature(fact: &TypeFact) -> Option<String> {
    match fact {
        TypeFact::Is { signature, .. } => Some(signature.clone()),
        TypeFact::RefinedIs { base_signature, .. } => Some(base_signature.clone()),
        _ => None,
    }
}

/// The direct supertypes (parents) of `base_signature`, taken from the type
/// extension rules the registry collected for the type the base's own
/// `Declares:` target extends.
fn direct_parent_signatures(base_signature: &str, registry: &SignatureRegistry) -> Vec<String> {
    registry
        .extension_rules
        .iter()
        .filter(|rule| rule.subtype_signature == base_signature)
        .filter_map(|rule| extension_rule_supertype_signature(&rule.target))
        .collect()
}

/// Whether an `implicitly:`-marked group's `specifies:` clause literally names the
/// parent type's refinement: the same adjective(s) applied to a direct supertype
/// of the refined base type.
fn implicit_specifies_names_parent_refinement(
    group: &RefinesGroup,
    heading: &RefinedCommandHeader,
    parents: &[String],
) -> bool {
    let Some(specifies) = &group.specifies else {
        return false;
    };
    let Some(DeclarationRelation::Is(TypeExpression::RefinedCommand(target))) =
        &specifies.argument.relation
    else {
        return false;
    };
    if refined_command_header_adjective_key(heading)
        != refined_command_expression_adjective_key(target)
    {
        return false;
    }
    let target_base = format!("\\{}", format_refined_tail(&target.refined_tail));
    parents.contains(&target_base)
}

/// Validates the optional `implicitly:`/`explicitly:` marker on a `Refines:`
/// group.
///
/// Both markers are only meaningful when the refined base type is a subtype of
/// another type (so that a supertype refinement could be inherited).  Given that:
///
///   * `implicitly:` asserts the group merely restates the inherited definition,
///     so its body must contain nothing beyond the inherited `specifies:` clause
///     (plus scaffolding `using:`/`when:`), and that `specifies:` clause must
///     literally name the parent type's refinement — the same adjective(s)
///     applied to a direct supertype of the refined base type.
///   * `explicitly:` asserts the group overrides the inherited definition, so it
///     must add at least one property beyond the inherited `specifies:` clause;
///     otherwise it is the trivial case that should be marked `implicitly:`.
fn check_refines_marker(
    group: &RefinesGroup,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(marker) = group.refinement_kind else {
        return;
    };
    let CommandHeader::Refined(heading) = &group.heading else {
        return;
    };
    let location = locator.locate_heading(&shape_for_header(&group.heading));

    let base_signature = refined_command_header_base_signature(heading);
    let parents = direct_parent_signatures(&base_signature, registry);

    if parents.is_empty() {
        emit_error(
            event_log,
            path,
            location,
            "`implicitly:` and `explicitly:` may only be used when the `Refines:` base type is a \
             subtype of another type (its `Declares:` target names a type it extends); the base \
             here is not",
        );
        return;
    }

    let has_specifies = group.specifies.is_some();
    let adds_properties = group.satisfies.is_some()
        || group.requires.is_some()
        || group.enables.is_some()
        || group.justification.is_some();

    match marker {
        RefinementKind::Implicit => {
            if !has_specifies {
                emit_error(
                    event_log,
                    path,
                    location,
                    "A `Refines:` marked `implicitly:` must restate the inherited definition with an \
                     `specifies:` clause naming the supertype's refinement",
                );
            } else if adds_properties {
                emit_error(
                    event_log,
                    path,
                    location,
                    "A `Refines:` marked `implicitly:` must contain only the inherited `specifies:` \
                     clause; it must not add `satisfies:`, `Requires:`, `Enables:`, or `Justification:`. \
                     Mark it `explicitly:` if the definition is meant to differ",
                );
            } else if !implicit_specifies_names_parent_refinement(group, heading, &parents) {
                emit_error(
                    event_log,
                    path,
                    location,
                    "A `Refines:` marked `implicitly:` must name the parent type's refinement in its \
                     `specifies:` clause: the same adjective(s) applied to a supertype of the refined \
                     base type",
                );
            }
        }
        RefinementKind::Explicit => {
            if !adds_properties {
                emit_error(
                    event_log,
                    path,
                    location,
                    "A `Refines:` marked `explicitly:` must add at least one property beyond the \
                     inherited `specifies:` clause (for example a `satisfies:` section); the trivial \
                     case should be marked `implicitly:`",
                );
            }
        }
    }
}

/// Reports each `specifies:` item of a non-abstract `Defines:` that states a type
/// but supplies no value.
///
/// A concrete declaration has to say what its parts *are*, either directly with
/// `:=` or indirectly in `expresses:` (`C is \real.function` plus a `piecewise:`
/// that defines `C`). A specification with neither is what `abstractly:` is for:
/// it leaves the symbol for a `Realizes:` to supply.
fn validate_defines_specifies_items(
    group: &DefinesGroup,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    if group.abstractly {
        return;
    }
    validate_concrete_specifies_items(
        &group.specifies,
        &group.expresses,
        "mark this `Defines:` `abstractly:`",
        path,
        locator,
        event_log,
    );
}

/// Reports each `specifies:` item of a group that must be concrete — a `Defines:`
/// without `abstractly:`, or a `Realizes:` — that states a specification but
/// supplies no value.
fn validate_concrete_specifies_items(
    specifies: &Option<DefinesSpecifiesSection>,
    expresses: &Option<ExpressesSection>,
    remedy: &str,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let expressed = expresses_bound_symbols(expresses);
    for statement in specifies_statements(specifies) {
        if statement.definition.is_none() && statement.relation.is_none() {
            for subject in declaration_subject_keys(statement) {
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(&subject),
                    format!(
                        "`specifies:` item `{subject}` must either define its subject with `:=` or state its type"
                    ),
                );
            }
            continue;
        }
        if !statement_is_abstract(statement, &expressed) {
            continue;
        }
        for subject in declaration_subject_keys(statement) {
            emit_error(
                event_log,
                path,
                locator.locate_symbol(&subject),
                format!(
                    "`{subject}` states a specification but no value; define it with `:=`, define it in `expresses:`, or {remedy}"
                ),
            );
        }
    }
}

/// The abstract declaration a `Realizes:` target names, if it names one.
///
/// The target is written `Realizes: Nb := \naturals` — a `:=` because a
/// `Defines:` introduces a value, where a `Declares:` type would be named with
/// `is`.
fn realized_declaration<'a>(
    group: &RealizesGroup,
    registry: &'a SignatureRegistry,
) -> Option<(String, &'a AbstractDeclaration)> {
    let definition = group.realizes.argument.definition.as_ref()?;
    let signature = command_signature_from_key(&key_for_expression(definition))?;
    let declaration = registry.abstract_declarations.get(&signature)?;
    Some((signature, declaration))
}

/// Validates that a `Realizes:` names an abstract declaration and supplies every
/// symbol that declaration left abstract.
fn validate_realizes_target(
    group: &RealizesGroup,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let statement = &group.realizes.argument;
    let subject = primary_subject_key(&statement.subject);
    let Some(definition) = &statement.definition else {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&subject),
            "A `Realizes:` must name the declaration it realizes with `:=`, as in `Realizes: Nb := \\naturals`".to_owned(),
        );
        return;
    };

    let key = key_for_expression(definition);
    let Some(signature) = command_signature_from_key(&key) else {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&subject),
            format!("`Realizes:` must name a command; `{key}` is not one"),
        );
        return;
    };

    if registry.abstract_declarations.contains_key(&signature) {
        validate_realized_symbols(group, &signature, path, locator, registry, event_log);
        return;
    }

    // The command exists but is the wrong kind, or does not exist at all — the
    // reference walk reports the latter, so only the former is added here.
    if let Some(entry) = registry.definitions.get(&signature) {
        let label = entry.kind.label();
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&subject),
            format!(
                "`Realizes:` must name a `Defines:` marked `abstractly:`; `{key}` is a `{label}:`"
            ),
        );
    }
}

/// Reports each symbol the realized declaration left abstract that this
/// `Realizes:` does not supply.
fn validate_realized_symbols(
    group: &RealizesGroup,
    signature: &str,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(declaration) = registry.abstract_declarations.get(signature) else {
        return;
    };
    let realized = realized_symbols(group);
    let subject = primary_subject_key(&group.realizes.argument.subject);
    for fact in &declaration.abstract_facts {
        let abstract_symbol = fact_subject(fact);
        if realized.contains(abstract_symbol) {
            continue;
        }
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&subject),
            format!(
                "Missing realization for abstract symbol `{abstract_symbol}`; a `Realizes:` must supply every symbol its declaration leaves abstract"
            ),
        );
    }
}

/// The symbols a `Realizes:` supplies, from its `specifies:` items and `expresses:`.
fn realized_symbols(group: &RealizesGroup) -> BTreeSet<String> {
    let mut realized = expresses_bound_symbols(&group.expresses);
    for statement in specifies_statements(&group.specifies) {
        realized.extend(declaration_subject_keys(statement));
    }
    realized
}

/// Brings the realized declaration's abstract facts into scope, so a `specifies:`
/// item can be checked against the specification it is realizing.
fn assume_realized_declaration_components(
    group: &RealizesGroup,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    let Some((_, declaration)) = realized_declaration(group, registry) else {
        return;
    };
    for fact in &declaration.abstract_facts {
        context.declare_name(fact_subject(fact));
        context.add_fact(fact.clone());
    }
}

fn validate_refines_target(
    group: &RefinesGroup,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let statement = &group.refines.argument;
    if statement.relation.is_some() || statement.definition.is_some() {
        emit_error(
            event_log,
            path,
            locator.locate_heading(&shape_for_header(&group.heading)),
            "`Refines:` must have the form `Refines: <form>` or `Refines: <matching form> ::= <matching expansion>`; the refined target is inferred from the heading",
        );
        return;
    }

    let base_infos = refines_base_infos(&group.heading, registry);
    if base_infos.is_empty() {
        return;
    }

    let subject_shape = is_subject_shape(&statement.subject);
    let expansion_shape = statement.expansion.as_ref().map(is_subject_shape);
    let tuple = statement
        .expansion
        .as_ref()
        .and_then(is_subject_first_form)
        .and_then(form_or_declaration_tuple_form);
    let component_shapes = tuple.map(tuple_form_component_shapes);

    if base_infos.iter().any(|info| {
        refines_target_shapes_match(
            &subject_shape,
            expansion_shape.as_ref(),
            component_shapes.as_deref(),
            info,
        )
    }) {
        return;
    }

    if tuple.is_some() {
        emit_refines_destructuring_mismatch(
            group,
            component_shapes.as_deref(),
            path,
            locator,
            registry,
            event_log,
        );
        return;
    }

    let expected = base_infos
        .iter()
        .find_map(|info| {
            info.described_subject_shape.as_ref().map(|subject| {
                format_refines_target_shape(subject, info.described_expansion_shape.as_ref())
            })
        })
        .unwrap_or_else(|| "an unspecified form".to_owned());
    let actual = format_refines_target_shape(&subject_shape, expansion_shape.as_ref());
    emit_error(
        event_log,
        path,
        locator.locate_heading(&shape_for_header(&group.heading)),
        format!(
            "`Refines:` target has shape {actual}, but the base `Declares:` target has shape {expected}"
        ),
    );
}

/// A refinement may omit the base target's trailing information: a bare name is
/// always sufficient, and an exact subject may omit the expansion. Every shape
/// it does include must match the base declaration. Tuple expansions additionally
/// preserve each component's positional shape.
fn target_shape_refines(base: &TargetShape, refined: &TargetShape) -> bool {
    if base == refined {
        return true;
    }
    match (base, refined) {
        (TargetShape::VariadicFunction(base_min), TargetShape::VariadicFunction(refined_min)) => {
            refined_min >= base_min
        }
        (TargetShape::VariadicFunction(base_min), TargetShape::Function(arity)) => {
            arity >= base_min
        }
        _ => false,
    }
}

fn refines_target_shapes_match(
    subject: &TargetShape,
    expansion: Option<&TargetShape>,
    component_shapes: Option<&[TargetShape]>,
    info: &DefinitionTypeInfo,
) -> bool {
    if expansion.is_none() && *subject == TargetShape::Name {
        return true;
    }
    if !info
        .described_subject_shape
        .as_ref()
        .is_some_and(|base| target_shape_refines(base, subject))
    {
        return false;
    }
    let Some(expansion) = expansion else {
        return true;
    };
    if !info
        .described_expansion_shape
        .as_ref()
        .is_some_and(|base| target_shape_refines(base, expansion))
    {
        return false;
    }
    component_shapes.is_none_or(|actual| info.component_shapes == actual)
}

fn format_refines_target_shape(subject: &TargetShape, expansion: Option<&TargetShape>) -> String {
    let subject = format_target_shape(subject);
    expansion
        .map(|shape| format!("{subject} ::= {}", format_target_shape(shape)))
        .unwrap_or(subject)
}

fn emit_refines_destructuring_mismatch(
    group: &RefinesGroup,
    actual: Option<&[TargetShape]>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let expected = refines_base_infos(&group.heading, registry)
        .into_iter()
        .find(|info| !info.component_shapes.is_empty())
        .map(|info| format_component_shapes(&info.component_shapes))
        .unwrap_or_else(|| "a non-destructured form".to_owned());
    let actual = actual
        .map(format_component_shapes)
        .unwrap_or_else(|| "a non-tuple expansion".to_owned());
    emit_error(
        event_log,
        path,
        locator.locate_heading(&shape_for_header(&group.heading)),
        format!(
            "`Refines:` destructuring has shape {actual}, but the base `Declares:` target has shape {expected}"
        ),
    );
}

fn format_component_shapes(shapes: &[TargetShape]) -> String {
    format!(
        "({})",
        shapes
            .iter()
            .map(format_target_shape)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn format_target_shape(shape: &TargetShape) -> String {
    match shape {
        TargetShape::Name => "value".to_owned(),
        TargetShape::Function(arity) => format!("function/{arity}"),
        TargetShape::VariadicFunction(min_arity) => format!("function/{min_arity}+"),
        TargetShape::Tuple(arity) => format!("tuple/{arity}"),
        TargetShape::Set => "set".to_owned(),
        TargetShape::Operator => "operator".to_owned(),
        TargetShape::Statement => "statement".to_owned(),
        TargetShape::Other => "other".to_owned(),
    }
}

fn validate_refined_spec_infix_header(
    group: &RefinesGroup,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let CommandHeader::InfixSpec(header) = &group.heading else {
        return;
    };
    if header.refinement.is_none()
        || form_or_declaration_subject_key(&header.left)
            == primary_subject_key(&group.refines.argument.subject)
    {
        return;
    }

    emit_error(
        event_log,
        path,
        locator.locate_heading(&shape_for_header(&group.heading)),
        "Refined spec-infix heading left operand must match the `Refines:` argument",
    );
}

fn validate_disambiguates(
    group: &DisambiguatesGroup,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    for branch in &group.branches {
        let mut context = TypeContext::default();
        context.defer_unresolved_provided_symbols = true;
        declare_form_or_declaration(&group.heading, &mut context);
        for clause in &branch.when.arguments {
            assume_clause(clause, &mut context, path, locator, registry, event_log);
        }
        check_expression(
            &branch.to.argument,
            &context,
            path,
            locator,
            registry,
            event_log,
        );
    }

    if let Some(else_) = &group.else_ {
        let mut context = TypeContext::default();
        context.defer_unresolved_provided_symbols = true;
        declare_form_or_declaration(&group.heading, &mut context);
        check_expression(
            &else_.argument,
            &context,
            path,
            locator,
            registry,
            event_log,
        );
    }
}

fn assume_described_type(
    heading: &CommandHeader,
    described: &DeclaresTarget,
    context: &mut TypeContext,
) {
    if matches!(heading, CommandHeader::InfixSpec(_)) {
        for header_shape in shapes_for_header(heading) {
            let Some((subject, target)) = header_shape
                .parameters
                .first()
                .cloned()
                .zip(header_shape.parameters.last().cloned())
            else {
                continue;
            };
            let args = if header_shape.parameters.len() > 2 {
                header_shape.parameters[1..header_shape.parameters.len() - 1].to_vec()
            } else {
                Vec::new()
            };
            context.add_fact(TypeFact::InfixSpec {
                subject,
                signature: header_shape.shape.signature,
                args,
                target,
            });
        }
        return;
    }

    let subject = described_target_subject_key(described);

    for header_shape in shapes_for_header(heading) {
        context.add_fact(TypeFact::Is {
            subject: subject.clone(),
            ty: header_shape.type_key,
            signature: header_shape.shape.signature,
        });
    }
}

fn assume_refines_base_type(
    heading: &CommandHeader,
    refined: &DeclarationStatement,
    context: &mut TypeContext,
) {
    if let CommandHeader::InfixSpec(spec) = heading
        && spec.refinement.is_some()
    {
        let mut base = spec.clone();
        base.refinement = None;
        for header_shape in shapes_for_infix_spec_header(&base) {
            let Some((subject, target)) = header_shape
                .parameters
                .first()
                .cloned()
                .zip(header_shape.parameters.last().cloned())
            else {
                continue;
            };
            let args = if header_shape.parameters.len() > 2 {
                header_shape.parameters[1..header_shape.parameters.len() - 1].to_vec()
            } else {
                Vec::new()
            };
            context.add_fact(TypeFact::InfixSpec {
                subject,
                signature: header_shape.shape.signature,
                args,
                target,
            });
        }
        return;
    }

    let CommandHeader::Refined(_) = heading else {
        return;
    };
    let subject = primary_subject_key(&refined.subject);

    for header_shape in shapes_for_header(heading) {
        let Some((ty, signature)) = refined_header_base_type_fact_parts(&header_shape) else {
            continue;
        };
        context.add_fact(TypeFact::Is {
            subject: subject.clone(),
            ty,
            signature,
        });
    }
}

fn refines_base_infos<'a>(
    heading: &CommandHeader,
    registry: &'a SignatureRegistry,
) -> Vec<&'a DefinitionTypeInfo> {
    if !matches!(heading, CommandHeader::Refined(_)) {
        return Vec::new();
    }
    shapes_for_header(heading)
        .into_iter()
        .filter_map(|shape| refined_header_base_type_fact_parts(&shape))
        .filter_map(|(_, signature)| registry.type_infos.get(&signature))
        .collect()
}

fn matching_refines_base_info<'a>(
    heading: &CommandHeader,
    component_shapes: &[TargetShape],
    registry: &'a SignatureRegistry,
) -> Option<&'a DefinitionTypeInfo> {
    refines_base_infos(heading, registry)
        .into_iter()
        .find(|info| info.component_shapes == component_shapes)
}

/// Binds a valid `Refines: G ::= (X, *, e)` expansion from the component
/// metadata of the base type named by the refined heading. Component names are
/// local aliases; their shapes and positions must match the base `Declares:`
/// target, while their types are instantiated positionally.
fn assume_refines_destructured_components(
    heading: &CommandHeader,
    statement: &DeclarationStatement,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    let Some(tuple) = statement
        .expansion
        .as_ref()
        .and_then(is_subject_first_form)
        .and_then(form_or_declaration_tuple_form)
    else {
        return;
    };
    let component_shapes = tuple_form_component_shapes(tuple);
    let Some(info) = matching_refines_base_info(heading, &component_shapes, registry) else {
        return;
    };
    let component_names = tuple_form_component_names(tuple);
    let subject = primary_subject_key(&statement.subject);
    for component in &component_names {
        context.declare_name(component.clone());
    }
    for fact in instantiate_component_type_facts(info, &subject, &component_names, context) {
        context.add_fact(fact);
    }
    context.add_destructured_components(subject, component_names);
}

fn refined_header_base_type_fact_parts(header_shape: &HeaderShape) -> Option<(String, String)> {
    let signature_segments = split_refined_key(&header_shape.shape.signature)?;
    let type_key_segments = split_refined_key(&header_shape.type_key)?;
    let signature = format!("\\{}", signature_segments.last()?);
    let ty = format!("\\{}", type_key_segments.last()?);
    Some((ty, signature))
}

fn validate_spec_infix_declares_header(
    heading: &CommandHeader,
    described: &DeclaresTarget,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let CommandHeader::InfixSpec(header) = heading else {
        return;
    };

    if form_or_declaration_subject_key(&header.left) == described_target_subject_key(described) {
        return;
    }

    emit_error(
        event_log,
        path,
        locator.locate_heading(&shape_for_infix_spec_header(header)),
        "Spec-infix Declares heading left operand must match the Declares argument",
    );
}

fn validate_theorem_like(
    sections: TheoremLikeSections<'_>,
    base_context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut context = base_context.clone();
    if let Some(heading) = sections.heading {
        declare_header_symbols_checked(heading, &mut context, path, locator, registry, event_log);
    }

    if let Some(given) = sections.given {
        for statement in &given.arguments {
            introduce_given_statement_symbols(statement, &mut context, path, locator, event_log);
            assume_declaration_statement(
                statement,
                &mut context,
                path,
                locator,
                registry,
                event_log,
            );
        }
    }

    if let Some(where_) = sections.where_ {
        for clause in &where_.arguments {
            assume_asserted_clause(clause, &mut context, path, locator, registry, event_log);
        }
    }

    reject_specification_clauses(&sections.then.arguments, path, locator, event_log);
    for clause in &sections.then.arguments {
        check_clause(clause, &context, path, locator, registry, event_log);
    }

    if let Some(iff) = sections.iff {
        reject_specification_clauses(&iff.arguments, path, locator, event_log);
        for clause in &iff.arguments {
            check_clause(clause, &context, path, locator, registry, event_log);
        }
    }

    // The prose inherits the theorem introduction, but not names bound only
    // inside an existential (or another nested clause) in the conclusion.
    let mut prose_context = context.clone();
    prose_context.set_local_expression_aliases(local_expression_aliases(sections.aliases));
    check_proto_group_scoped_text(
        sections.proto_group,
        &prose_context,
        path,
        registry,
        event_log,
    );
}

fn local_expression_aliases(section: Option<&AliasesSection>) -> Vec<ExpressionAlias> {
    section
        .into_iter()
        .flat_map(|section| &section.arguments)
        .filter_map(|item| match item {
            AliasItem::Alias(group) => match &group.alias.argument {
                AliasKind::Expression(alias) => Some(alias.clone()),
                AliasKind::SpecOperator(_) => None,
            },
        })
        .collect()
}

fn assume_optional_using(
    using: &Option<UsingSection>,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if let Some(using) = using {
        for statement in &using.arguments {
            introduce_declaration_statement_symbols(statement, context, path, locator, event_log);
            assume_declaration_statement(statement, context, path, locator, registry, event_log);
        }
    }
}

/// Assumes and checks the items of a `Defines:`/`Realizes:` `specifies:` section.
fn assume_optional_specifies(
    specifies: &Option<DefinesSpecifiesSection>,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if let Some(specifies) = specifies {
        for item in &specifies.arguments {
            assume_is_or_via_item(item, context, path, locator, registry, event_log);
        }
    }
}

/// Assumes an `expresses:` section: declaration clauses introduce their symbols
/// and facts, and every other clause is checked in place.
fn assume_optional_expresses(
    expresses: &Option<ExpressesSection>,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(expresses) = expresses else {
        return;
    };
    for clause in &expresses.arguments {
        if let Clause::Declaration(statement) = clause {
            assume_declaration_statement(statement, context, path, locator, registry, event_log);
        } else {
            check_clause(clause, context, path, locator, registry, event_log);
        }
    }
}

fn assume_optional_declares_specifies(
    specifies: &Option<DeclaresSpecifiesSection>,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if let Some(specifies) = specifies {
        for item in &specifies.arguments {
            assume_is_or_via_item(item, context, path, locator, registry, event_log);
        }
    }
}

fn assume_is_or_via_item(
    item: &IsOrViaItem,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match item {
        IsOrViaItem::IsVia(statement) => {
            declare_is_subject(&statement.is_statement.subject, context);
            check_is_statement(
                &statement.is_statement,
                context,
                path,
                locator,
                registry,
                event_log,
            );
            check_form_or_declaration(&statement.via, context, path, locator, event_log);
            for fact in facts_from_is_statement(&statement.is_statement) {
                context.add_fact(fact);
            }
            for fact in facts_from_is_via_view(statement, context, registry) {
                context.add_fact(fact);
            }
        }
        IsOrViaItem::Declaration(statement) => {
            assume_declaration_statement(statement, context, path, locator, registry, event_log);
        }
        // Check the `have:` specification against its `asserting:` facts, then
        // contribute its typing facts to the surrounding context (this is the
        // sole pass over `specifies:` items, so the check happens here).
        IsOrViaItem::Have(group) => {
            check_have_group(group, context, path, locator, registry, event_log);
            for statement in have_group_declarations(group) {
                declare_declaration_statement_subjects(statement, context);
                for fact in facts_from_declaration_statement_in_context(statement, context) {
                    context.add_fact(fact);
                }
            }
        }
        // A labeled specification whose `[:label:]` matches a `Justification:`
        // entry is established via that entry's `have:`/`asserting:`; then its
        // facts are contributed. An unmatched label is checked inline as normal.
        IsOrViaItem::Labeled { label, item } => {
            if establish_labeled_specification(
                label, item, context, path, locator, registry, event_log,
            ) {
                assume_is_or_via_item_facts(item, context, registry);
            } else {
                assume_is_or_via_item(item, context, path, locator, registry, event_log);
            }
        }
    }
}

/// Checks a `have:` group. Any `asserting:` items are taken as true and used to
/// check the `have:` items; `by:`/`because:` are justification whose command and
/// theorem references are reference-validated elsewhere but which are never
/// proven as logical consequences.
fn check_have_group(
    group: &HaveGroup,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut asserted = context.clone();
    if let Some(asserting) = &group.asserting {
        for clause in &asserting.arguments {
            assume_asserted_clause(clause, &mut asserted, path, locator, registry, event_log);
        }
    }
    for clause in &group.have.arguments {
        check_clause(clause, &asserted, path, locator, registry, event_log);
    }
}

/// Builds the `label -> have:/asserting: group` map for a `Justification:`
/// section from each entry's `for:` label references (and optional `[label]` heading).
fn build_justification_map(
    justification: &Option<JustificationSection>,
) -> HashMap<String, HaveGroup> {
    let mut map = HashMap::new();
    if let Some(section) = justification {
        for group in &section.arguments {
            if let Some(for_) = &group.for_ {
                for label in &for_.arguments {
                    map.insert(label.to_string(), group.clone());
                }
            }
            if let Some(heading) = &group.heading {
                map.insert(heading.parts.join("."), group.clone());
            }
        }
    }
    map
}

/// The canonical key of the specification an `IsOrViaItem` states, used to check
/// that a labeled item and the `Justification:` entry it references restate the
/// same specification. `None` for shapes without a simple key.
fn spec_key_for_is_or_via_item(item: &IsOrViaItem) -> Option<String> {
    match item {
        IsOrViaItem::Declaration(statement) => Some(key_for_declaration_statement(statement)),
        IsOrViaItem::Labeled { item, .. } => spec_key_for_is_or_via_item(item),
        IsOrViaItem::IsVia(_) | IsOrViaItem::Have(_) => None,
    }
}

/// The canonical key of the specification a `have:` clause states.
fn spec_key_for_clause(clause: &Clause) -> Option<String> {
    match clause {
        Clause::Declaration(statement) => Some(key_for_declaration_statement(statement)),
        Clause::Expression(expression) => Some(key_for_expression(expression)),
        _ => None,
    }
}

/// Whether a `Justification:` entry's `have:` restates exactly the labeled item it
/// justifies (a single `have:` clause equal to the item). An item without a simple
/// key is treated as matching so no spurious mismatch is reported.
fn justification_have_matches_item(group: &HaveGroup, item: &IsOrViaItem) -> bool {
    let Some(item_key) = spec_key_for_is_or_via_item(item) else {
        return true;
    };
    justification_have_matches_key(group, &item_key)
}

fn justification_have_matches_key(group: &HaveGroup, item_key: &str) -> bool {
    let have_keys: Vec<String> = group
        .have
        .arguments
        .iter()
        .filter_map(spec_key_for_clause)
        .collect();
    have_keys.len() == 1 && have_keys[0] == item_key
}

/// Resolves labels stored directly on a declaration statement. Statement
/// parsers retain these labels in every declaration-bearing context, including
/// ordinary clauses and quantifier bindings.
fn establish_labeled_declaration_statement(
    statement: &DeclarationStatement,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) -> bool {
    let item_key = key_for_declaration_statement(statement);
    if let Some(label) = &statement.label {
        let key = label.parts.join(".");
        let Some(group) = context.justification(&key).cloned() else {
            return false;
        };
        if !justification_have_matches_key(&group, &item_key) {
            emit_error(
                event_log,
                path,
                declaration_subject_keys(statement)
                    .into_iter()
                    .next()
                    .and_then(|name| locator.locate_symbol(&name)),
                format!(
                    "The `have:` of `Justification:` entry `[{key}]` must restate the labeled specification exactly"
                ),
            );
        }
        check_have_group(&group, context, path, locator, registry, event_log);
        return true;
    }
    false
}

/// Checks a labeled expression under the assertions supplied by its matching
/// `Justification:` entry. This works at any expression depth because labeled
/// expressions are ordinary primary expressions in the formulation grammar.
fn establish_labeled_expression(
    label: &Label,
    expression: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) -> bool {
    let key = label.parts.join(".");
    let Some(group) = context.justification(&key).cloned() else {
        return false;
    };
    if !justification_have_matches_key(&group, &key_for_expression(expression)) {
        emit_error(
            event_log,
            path,
            None,
            format!(
                "The `have:` of `Justification:` entry `[{key}]` must restate the labeled expression exactly"
            ),
        );
    }
    check_have_group(&group, context, path, locator, registry, event_log);
    true
}

/// The subject key of an `IsOrViaItem`, for locating diagnostics.
fn is_or_via_item_subject_key(item: &IsOrViaItem) -> Option<String> {
    match item {
        IsOrViaItem::Declaration(statement) => {
            declaration_subject_keys(statement).into_iter().next()
        }
        IsOrViaItem::Labeled { item, .. } => is_or_via_item_subject_key(item),
        IsOrViaItem::IsVia(_) | IsOrViaItem::Have(_) => None,
    }
}

/// Contributes the typing facts of an `IsOrViaItem` to `context` without checking
/// it — used after a labeled item has already been established via a
/// `Justification:` entry, so the specification is taken as given.
fn assume_is_or_via_item_facts(
    item: &IsOrViaItem,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    match item {
        IsOrViaItem::IsVia(statement) => {
            declare_is_subject(&statement.is_statement.subject, context);
            for fact in facts_from_is_statement(&statement.is_statement) {
                context.add_fact(fact);
            }
            for fact in facts_from_is_via_view(statement, context, registry) {
                context.add_fact(fact);
            }
        }
        IsOrViaItem::Declaration(statement) => {
            declare_declaration_statement_subjects(statement, context);
            for fact in facts_from_declaration_statement_in_context(statement, context) {
                context.add_fact(fact);
            }
        }
        IsOrViaItem::Have(group) => {
            for statement in have_group_declarations(group) {
                declare_declaration_statement_subjects(statement, context);
                for fact in facts_from_declaration_statement_in_context(statement, context) {
                    context.add_fact(fact);
                }
            }
        }
        IsOrViaItem::Labeled { item, .. } => assume_is_or_via_item_facts(item, context, registry),
    }
}

/// Resolves a `[:label:]`-labeled specification against the `Justification:`
/// entries in `context`. When the label matches an entry, verifies the entry
/// restates `item`, establishes `item` via the entry's `have:`/`asserting:`, and
/// returns `true`; a label with no matching entry returns `false` so the caller
/// checks the item inline.
fn establish_labeled_specification(
    label: &Label,
    item: &IsOrViaItem,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) -> bool {
    let key = label.to_string();
    let Some(group) = context.justification(&key).cloned() else {
        return false;
    };
    if !justification_have_matches_item(&group, item) {
        let position =
            is_or_via_item_subject_key(item).and_then(|name| locator.locate_symbol(&name));
        emit_error(
            event_log,
            path,
            position,
            format!(
                "The `have:` of `Justification:` entry `[{key}]` must restate the labeled \
                 specification exactly"
            ),
        );
    }
    check_have_group(&group, context, path, locator, registry, event_log);
    true
}

/// Collects the labels referenced by labeled specifications inside an
/// `IsOrViaItem` (the `[:label:]` of any `Labeled` wrapper).
fn collect_is_or_via_referenced_labels(item: &IsOrViaItem, labels: &mut BTreeSet<String>) {
    match item {
        IsOrViaItem::Labeled { label, item, .. } => {
            labels.insert(label.to_string());
            collect_is_or_via_referenced_labels(item, labels);
        }
        IsOrViaItem::Declaration(statement) => {
            collect_declaration_referenced_labels(statement, labels)
        }
        IsOrViaItem::IsVia(_) | IsOrViaItem::Have(_) => {}
    }
}

fn collect_declaration_referenced_labels(
    statement: &DeclarationStatement,
    labels: &mut BTreeSet<String>,
) {
    if let Some(label) = &statement.label {
        labels.insert(label.parts.join("."));
    }
    if let Some(definition) = &statement.definition {
        collect_expression_referenced_labels(definition, labels);
    }
    match &statement.relation {
        Some(DeclarationRelation::Spec { target, .. }) => {
            collect_expression_referenced_labels(target, labels)
        }
        Some(DeclarationRelation::InfixSpec { spec, target }) => {
            for expression in infix_spec_arguments(spec) {
                collect_expression_referenced_labels(expression, labels);
            }
            collect_expression_referenced_labels(target, labels);
        }
        Some(DeclarationRelation::Is(ty)) => collect_type_referenced_labels(ty, labels),
        None => {}
    }
}

fn collect_expression_referenced_labels(expression: &Expression, labels: &mut BTreeSet<String>) {
    match &expression.kind {
        ExpressionKind::Name(_)
        | ExpressionKind::InferredName(_)
        | ExpressionKind::VariadicSlice(_)
        | ExpressionKind::SubsetCall(_) => {}
        ExpressionKind::IndexedCall(call) => {
            for index in &call.indices {
                collect_expression_referenced_labels(index, labels);
            }
        }
        ExpressionKind::VariadicAssignment { value, .. } => {
            collect_expression_referenced_labels(value, labels)
        }
        ExpressionKind::FunctionCall { arguments, .. } => {
            for argument in arguments {
                collect_expression_referenced_labels(argument, labels);
            }
        }
        ExpressionKind::FunctionNamedCall { elements, .. } => {
            for element in elements {
                collect_expression_referenced_labels(&element.expression, labels);
            }
        }
        ExpressionKind::MemberCall {
            owner, arguments, ..
        } => {
            collect_expression_referenced_labels(owner, labels);
            for argument in arguments {
                collect_expression_referenced_labels(argument, labels);
            }
        }
        ExpressionKind::MemberAccess { owner, .. }
        | ExpressionKind::Prefix {
            expression: owner, ..
        }
        | ExpressionKind::Postfix {
            expression: owner, ..
        }
        | ExpressionKind::Grouped {
            expression: owner, ..
        } => collect_expression_referenced_labels(owner, labels),
        ExpressionKind::Labeled {
            expression: inner,
            label,
            ..
        } => {
            labels.insert(label.to_string());
            collect_expression_referenced_labels(inner, labels);
        }
        ExpressionKind::Tuple(elements) => {
            for element in elements {
                if let TupleExpressionElement::Expression(expression) = element {
                    collect_expression_referenced_labels(expression, labels);
                }
            }
        }
        ExpressionKind::Set(set) => {
            collect_set_target_referenced_labels(&set.target, labels);
            for spec in &set.specs {
                collect_expression_referenced_labels(spec, labels);
            }
            if let Some(predicate) = &set.predicate {
                match predicate {
                    SetPredicate::Expression(expression) => {
                        collect_expression_referenced_labels(expression, labels)
                    }
                    SetPredicate::Definition { target, value, .. } => {
                        collect_set_target_referenced_labels(target, labels);
                        collect_expression_referenced_labels(value, labels);
                    }
                }
            }
        }
        ExpressionKind::Command(command) => {
            collect_command_referenced_labels(command, labels);
        }
        ExpressionKind::BuiltinCommand(command) => {
            if let Some(SymbolicFormArg::Expression(expression)) = extract_symbolic_form_arg(command)
            {
                collect_expression_referenced_labels(&expression, labels);
            } else {
                for args in command
                    .head_args
                    .iter()
                    .chain(command.tail.iter().flat_map(|tail| tail.args.iter()))
                {
                    for argument in &args.arguments {
                        match argument {
                            BuiltinCommandArgument::Expression(expression) => {
                                collect_expression_referenced_labels(expression, labels)
                            }
                            BuiltinCommandArgument::Declaration(statement) => {
                                collect_declaration_referenced_labels(statement, labels)
                            }
                            BuiltinCommandArgument::Text(_)
                            | BuiltinCommandArgument::LabelRef(_) => {}
                        }
                    }
                }
            }
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            collect_expression_referenced_labels(left, labels);
            for argument in infix_command_arguments(command) {
                collect_expression_referenced_labels(argument, labels);
            }
            collect_expression_referenced_labels(right, labels);
        }
        ExpressionKind::InfixSpecStatement { left, spec, right } => {
            collect_expression_referenced_labels(left, labels);
            for argument in infix_spec_arguments(spec) {
                collect_expression_referenced_labels(argument, labels);
            }
            collect_expression_referenced_labels(right, labels);
        }
        ExpressionKind::Binary { left, right, .. }
        | ExpressionKind::Satisfies {
            subject: left,
            spec: right,
        }
        | ExpressionKind::Mapping {
            lhs: left,
            rhs: right,
        }
        | ExpressionKind::MemberOf {
            subject: left,
            collection: right,
        } => {
            collect_expression_referenced_labels(left, labels);
            collect_expression_referenced_labels(right, labels);
        }
        ExpressionKind::FreshFor { symbol, target } => {
            collect_expression_referenced_labels(symbol, labels);
            collect_expression_referenced_labels(target, labels);
        }
        ExpressionKind::SpecStatement(statement) | ExpressionKind::SpecPredicate(statement) => {
            collect_expression_referenced_labels(&statement.subject, labels)
        }
        ExpressionKind::SpecStatementExpr {
            subject, target, ..
        } => {
            collect_expression_referenced_labels(subject, labels);
            collect_expression_referenced_labels(target, labels);
        }
        ExpressionKind::SpecLiteral(literal) => match &literal.form {
            SpecLiteralForm::Is(ty) => collect_type_referenced_labels(ty, labels),
            SpecLiteralForm::Spec { target, .. } => {
                collect_expression_referenced_labels(target, labels)
            }
        },
        ExpressionKind::IsPredicate { subject, command }
        | ExpressionKind::IsNotPredicate { subject, command } => {
            collect_expression_referenced_labels(subject, labels);
            for argument in command_expression_arguments(command) {
                collect_expression_referenced_labels(argument, labels);
            }
        }
        ExpressionKind::IsRefinedPredicate { subject, command }
        | ExpressionKind::IsNotRefinedPredicate { subject, command } => {
            collect_expression_referenced_labels(subject, labels);
            for argument in refined_command_expression_arguments(command) {
                collect_expression_referenced_labels(argument, labels);
            }
        }
        ExpressionKind::IsBuiltinPredicate { subject, ty }
        | ExpressionKind::IsNotBuiltinPredicate { subject, ty }
        | ExpressionKind::IsType { subject, ty } => {
            collect_expression_referenced_labels(subject, labels);
            collect_type_referenced_labels(ty, labels);
        }
        ExpressionKind::Coercion { ty, value, .. } => {
            collect_type_referenced_labels(ty, labels);
            collect_expression_referenced_labels(value, labels);
        }
    }
}

fn collect_command_referenced_labels(command: &CommandExpression, labels: &mut BTreeSet<String>) {
    for argument in command_expression_arguments(command) {
        collect_expression_referenced_labels(argument, labels);
    }
    if let Some(command_context) = &command.context {
        for argument in &command_context.arguments {
            match argument {
                CommandContextArgument::Assignment { value, .. }
                | CommandContextArgument::Expression(value) => {
                    collect_expression_referenced_labels(value, labels)
                }
                CommandContextArgument::Declaration(statement) => {
                    collect_declaration_referenced_labels(statement, labels)
                }
                CommandContextArgument::Text(_) => {}
            }
        }
    }
}

fn collect_type_referenced_labels(ty: &TypeExpression, labels: &mut BTreeSet<String>) {
    match ty {
        TypeExpression::Builtin { .. } | TypeExpression::Parameter { .. } => {}
        TypeExpression::Command(command) => collect_command_referenced_labels(command, labels),
        TypeExpression::RefinedCommand(command) => {
            for argument in refined_command_expression_arguments(command) {
                collect_expression_referenced_labels(argument, labels);
            }
        }
        TypeExpression::Tuple(tuple) => {
            for spec in &tuple.elements {
                collect_function_type_spec_referenced_labels(spec, labels);
            }
        }
        TypeExpression::Set(set) => match &set.element {
            SetTypeElement::Spec(spec) => {
                collect_function_type_spec_referenced_labels(spec, labels)
            }
            SetTypeElement::Tuple(tuple) => {
                for spec in &tuple.elements {
                    collect_function_type_spec_referenced_labels(spec, labels);
                }
            }
        },
        TypeExpression::Function(function) => {
            for spec in function
                .inputs
                .iter()
                .chain(std::iter::once(&function.output))
            {
                collect_function_type_spec_referenced_labels(spec, labels);
            }
        }
    }
}

fn collect_function_type_spec_referenced_labels(
    spec: &FunctionTypeSpec,
    labels: &mut BTreeSet<String>,
) {
    match &spec.kind {
        FunctionTypeSpecKind::Is(ty) => collect_type_referenced_labels(ty, labels),
        FunctionTypeSpecKind::Spec { target, .. } => {
            collect_expression_referenced_labels(target, labels)
        }
    }
}

fn collect_set_target_referenced_labels(target: &SetTarget, labels: &mut BTreeSet<String>) {
    match &target.kind {
        SetTargetKind::Name(_) | SetTargetKind::PlaceholderForm(_) => {}
        SetTargetKind::Expression { expression, .. } => {
            collect_expression_referenced_labels(expression, labels)
        }
        SetTargetKind::Alias { target, .. } | SetTargetKind::Introduction { target, .. } => {
            collect_set_target_referenced_labels(target, labels)
        }
        SetTargetKind::Function { arguments, .. } => {
            for argument in arguments {
                collect_set_target_referenced_labels(argument, labels);
            }
        }
        SetTargetKind::Tuple(elements) => {
            for element in elements {
                if let SetTargetElement::Target(target) = element {
                    collect_set_target_referenced_labels(target, labels);
                }
            }
        }
    }
}

fn clause_heading(clause: &Clause) -> Option<&LabelHeader> {
    match clause {
        Clause::Not(g) => g.heading.as_ref(),
        Clause::AllOf(g) => g.heading.as_ref(),
        Clause::AnyOf(g) => g.heading.as_ref(),
        Clause::OneOf(g) => g.heading.as_ref(),
        Clause::Equivalently(g) => g.heading.as_ref(),
        Clause::Exists(g) => g.heading.as_ref(),
        Clause::ExistsUnique(g) => g.heading.as_ref(),
        Clause::ForAll(g) => g.heading.as_ref(),
        Clause::Let(g) => g.heading.as_ref(),
        Clause::If(g) => g.heading.as_ref(),
        Clause::Iff(g) => g.heading.as_ref(),
        Clause::Piecewise(g) => g.heading.as_ref(),
        Clause::Have(g) => g.heading.as_ref(),
        Clause::Declaration(_) | Clause::Expression(_) => None,
    }
}

fn collect_clause_referenced_labels(clause: &Clause, labels: &mut BTreeSet<String>) {
    if let Some(heading) = clause_heading(clause) {
        labels.insert(heading.parts.join("."));
    }
    match clause {
        Clause::Not(group) => collect_clause_referenced_labels(&group.not.argument, labels),
        Clause::AllOf(group) => {
            for clause in &group.all_of.arguments {
                collect_clause_referenced_labels(clause, labels);
            }
        }
        Clause::AnyOf(group) => {
            for clause in &group.any_of.arguments {
                collect_clause_referenced_labels(clause, labels);
            }
        }
        Clause::OneOf(group) => {
            for clause in &group.one_of.arguments {
                collect_clause_referenced_labels(clause, labels);
            }
        }
        Clause::Equivalently(group) => {
            for clause in &group.equivalently.arguments {
                collect_clause_referenced_labels(clause, labels);
            }
        }
        Clause::Exists(group) => {
            for item in &group.exists.arguments {
                let BindingOrSpec::Declaration(statement) = item;
                collect_declaration_referenced_labels(statement, labels);
            }
            if let Some(section) = &group.such_that {
                for clause in &section.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
        }
        Clause::ExistsUnique(group) => {
            for item in &group.exists_unique.arguments {
                let BindingOrSpec::Declaration(statement) = item;
                collect_declaration_referenced_labels(statement, labels);
            }
            if let Some(section) = &group.such_that {
                for clause in &section.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
        }
        Clause::ForAll(group) => {
            for item in &group.for_all.arguments {
                let BindingOrSpec::Declaration(statement) = item;
                collect_declaration_referenced_labels(statement, labels);
            }
            if let Some(section) = &group.where_ {
                for clause in &section.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            for clause in &group.then.arguments {
                collect_clause_referenced_labels(clause, labels);
            }
        }
        Clause::Let(group) => {
            for item in &group.let_.arguments {
                let BindingOrSpec::Declaration(statement) = item;
                collect_declaration_referenced_labels(statement, labels);
            }
            if let Some(section) = &group.where_ {
                for clause in &section.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            for clause in &group.then.arguments {
                collect_clause_referenced_labels(clause, labels);
            }
        }
        Clause::If(group) => {
            for clause in group
                .if_
                .arguments
                .iter()
                .chain(group.then.arguments.iter())
            {
                collect_clause_referenced_labels(clause, labels);
            }
        }
        Clause::Iff(group) => {
            for clause in group
                .iff
                .arguments
                .iter()
                .chain(group.then.arguments.iter())
            {
                collect_clause_referenced_labels(clause, labels);
            }
        }
        Clause::Piecewise(group) => {
            for clause in group
                .if_
                .arguments
                .iter()
                .chain(group.then.arguments.iter())
            {
                collect_clause_referenced_labels(clause, labels);
            }
            for branch in &group.else_if {
                for clause in branch
                    .else_if
                    .arguments
                    .iter()
                    .chain(branch.then.arguments.iter())
                {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(section) = &group.else_ {
                for clause in &section.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
        }
        Clause::Have(group) => {
            for clause in group.have.arguments.iter().chain(
                group
                    .asserting
                    .iter()
                    .flat_map(|section| section.arguments.iter()),
            ) {
                collect_clause_referenced_labels(clause, labels);
            }
        }
        Clause::Declaration(statement) => collect_declaration_referenced_labels(statement, labels),
        Clause::Expression(expression) => collect_expression_referenced_labels(expression, labels),
    }
}

fn collect_top_level_item_referenced_labels(
    item: &TopLevelItem,
    labels: &mut BTreeSet<String>,
) {
    match item {
        TopLevelItem::Declares(group) => {
            if let DeclaresTarget::Declaration(statement) = &group.declares.argument {
                collect_declaration_referenced_labels(statement, labels);
            }
            if let Some(extends) = &group.extends {
                for item in &extends.arguments {
                    collect_declaration_referenced_labels(&item.statement, labels);
                }
            }
            if let Some(specifies) = &group.specifies {
                for item in &specifies.arguments {
                    collect_is_or_via_referenced_labels(item, labels);
                }
            }
            if let Some(using) = &group.using {
                for statement in &using.arguments {
                    collect_declaration_referenced_labels(statement, labels);
                }
            }
            if let Some(when) = &group.when {
                for clause in &when.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(assuming) = &group.assuming {
                for clause in &assuming.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(satisfies) = &group.satisfies {
                for clause in &satisfies.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
        }
        TopLevelItem::Defines(group) => {
            collect_declaration_referenced_labels(&group.defines.argument, labels);
            if let Some(using) = &group.using {
                for statement in &using.arguments {
                    collect_declaration_referenced_labels(statement, labels);
                }
            }
            if let Some(when) = &group.when {
                for clause in &when.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(assuming) = &group.assuming {
                for clause in &assuming.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(specifies) = &group.specifies {
                for item in &specifies.arguments {
                    collect_is_or_via_referenced_labels(item, labels);
                }
            }
            if let Some(expresses) = &group.expresses {
                for clause in &expresses.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
        }
        TopLevelItem::Realizes(group) => {
            collect_declaration_referenced_labels(&group.realizes.argument, labels);
            if let Some(using) = &group.using {
                for statement in &using.arguments {
                    collect_declaration_referenced_labels(statement, labels);
                }
            }
            if let Some(when) = &group.when {
                for clause in &when.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(assuming) = &group.assuming {
                for clause in &assuming.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(specifies) = &group.specifies {
                for item in &specifies.arguments {
                    collect_is_or_via_referenced_labels(item, labels);
                }
            }
            if let Some(expresses) = &group.expresses {
                for clause in &expresses.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
        }
        TopLevelItem::Refines(group) => {
            collect_declaration_referenced_labels(&group.refines.argument, labels);
            if let Some(using) = &group.using {
                for statement in &using.arguments {
                    collect_declaration_referenced_labels(statement, labels);
                }
            }
            if let Some(when) = &group.when {
                for clause in &when.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(assuming) = &group.assuming {
                for clause in &assuming.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(specifies) = &group.specifies {
                collect_declaration_referenced_labels(&specifies.argument, labels);
            }
            if let Some(satisfies) = &group.satisfies {
                for clause in &satisfies.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
        }
        TopLevelItem::States(group) => {
            if let Some(using) = &group.using {
                for statement in &using.arguments {
                    collect_declaration_referenced_labels(statement, labels);
                }
            }
            if let Some(when) = &group.when {
                for clause in &when.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(assuming) = &group.assuming {
                for clause in &assuming.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            for clause in &group.that.arguments {
                collect_clause_referenced_labels(clause, labels);
            }
        }
        TopLevelItem::Axiom(group) => {
            if let Some(given) = &group.given {
                for statement in &given.arguments {
                    collect_declaration_referenced_labels(statement, labels);
                }
            }
            if let Some(where_) = &group.where_ {
                for clause in &where_.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            for clause in &group.then.arguments {
                collect_clause_referenced_labels(clause, labels);
            }
            if let Some(iff) = &group.iff {
                for clause in &iff.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
        }
        TopLevelItem::Theorem(group) => {
            if let Some(given) = &group.given {
                for statement in &given.arguments {
                    collect_declaration_referenced_labels(statement, labels);
                }
            }
            if let Some(where_) = &group.where_ {
                for clause in &where_.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            for clause in &group.then.arguments {
                collect_clause_referenced_labels(clause, labels);
            }
            if let Some(iff) = &group.iff {
                for clause in &iff.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(proof) = &group.proof {
                collect_prose_defined_labels(&proof.argument.0, labels);
            }
        }
        TopLevelItem::Conjecture(group) => {
            if let Some(given) = &group.given {
                for statement in &given.arguments {
                    collect_declaration_referenced_labels(statement, labels);
                }
            }
            if let Some(where_) = &group.where_ {
                for clause in &where_.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            for clause in &group.then.arguments {
                collect_clause_referenced_labels(clause, labels);
            }
            if let Some(iff) = &group.iff {
                for clause in &iff.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
        }
        TopLevelItem::Example(group) => {
            for item in &group.example.arguments {
                if let ExampleItem::Clause(clause) = item {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
        }
        TopLevelItem::Disambiguates(group) => {
            for branch in &group.branches {
                for clause in &branch.when.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
        }
        TopLevelItem::Equivalent(group) => {
            if let Some(using) = &group.using {
                for statement in &using.arguments {
                    collect_declaration_referenced_labels(statement, labels);
                }
            }
            if let Some(when) = &group.when {
                for clause in &when.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(assuming) = &group.assuming {
                for clause in &assuming.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            for expr in &group.to.arguments {
                collect_expression_referenced_labels(expr, labels);
            }
        }
        TopLevelItem::Relation(group) => {
            if let Some(using) = &group.using {
                for statement in &using.arguments {
                    collect_declaration_referenced_labels(statement, labels);
                }
            }
            if let Some(when) = &group.when {
                for clause in &when.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(assuming) = &group.assuming {
                for clause in &assuming.arguments {
                    collect_clause_referenced_labels(clause, labels);
                }
            }
            if let Some(specifies) = &group.specifies {
                match &specifies.argument {
                    RelationSpecifies::Statement(clause) => {
                        collect_clause_referenced_labels(clause, labels)
                    }
                    RelationSpecifies::Text(text) => {
                        collect_prose_defined_labels(&text.0, labels)
                    }
                }
            }
        }
        _ => {}
    }
}

/// Reports each `Justification:` entry of a `Declares:` group that no labeled
/// specification references. Every entry must justify some labeled item.
fn validate_declares_justification_usage(
    group: &DeclaresGroup,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let Some(justification) = &group.justification else {
        return;
    };
    let mut referenced = BTreeSet::new();
    if let DeclaresTarget::Declaration(statement) = &group.declares.argument {
        collect_declaration_referenced_labels(statement, &mut referenced);
    }
    if let Some(extends) = &group.extends {
        for item in &extends.arguments {
            collect_declaration_referenced_labels(&item.statement, &mut referenced);
        }
    }
    if let Some(specifies) = &group.specifies {
        for item in &specifies.arguments {
            collect_is_or_via_referenced_labels(item, &mut referenced);
        }
    }
    if let Some(using) = &group.using {
        for statement in &using.arguments {
            collect_declaration_referenced_labels(statement, &mut referenced);
        }
    }
    if let Some(when) = &group.when {
        for clause in &when.arguments {
            collect_clause_referenced_labels(clause, &mut referenced);
        }
    }
    if let Some(assuming) = &group.assuming {
        for clause in &assuming.arguments {
            collect_clause_referenced_labels(clause, &mut referenced);
        }
    }
    if let Some(satisfies) = &group.satisfies {
        for clause in &satisfies.arguments {
            collect_clause_referenced_labels(clause, &mut referenced);
        }
    }
    for entry in &justification.arguments {
        if let Some(for_) = &entry.for_ {
            for label in &for_.arguments {
                let key = label.to_string();
                if !referenced.contains(&key) {
                    emit_error(
                        event_log,
                        path,
                        locator.locate_symbol(label.parts.last().map(String::as_str).unwrap_or("")),
                        format!(
                            "`Justification:` entry `[{key}]` is not referenced by any labeled \
                             specification; every entry must justify a labeled item"
                        ),
                    );
                }
            }
        } else if let Some(heading) = &entry.heading {
            let key = heading.parts.join(".");
            if !referenced.contains(&key) {
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(heading.parts.last().map(String::as_str).unwrap_or("")),
                    format!(
                        "`Justification:` entry `[{key}]` is not referenced by any labeled \
                         specification; every entry must justify a labeled item"
                    ),
                );
            }
        } else {
            emit_error(
                event_log,
                path,
                None,
                "Each `Justification:` entry must have a `for:` section so a labeled \
                 specification can reference it",
            );
        }
    }
}

/// Assumes every clause of an optional `assuming:` or `suchThat:` section as true
/// via [`assume_asserted_clause`].
fn assume_optional_asserted_clauses<T>(
    section: &Option<T>,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) where
    T: ClauseSection,
{
    if let Some(section) = section {
        for clause in section.clauses() {
            assume_asserted_clause(clause, context, path, locator, registry, event_log);
        }
    }
}

/// Assumes an `asserting:`, `assuming:`, `where:` (on propositions and `forAll:`),
/// or `suchThat:` (on `exists:`/`existsUnique:`) clause as true. Unlike
/// [`assume_clause`], predicate questions (`A \:subset?:/ B`, `x "in"? X`,
/// `A is? \set`, `P is? \\statement`, `f is? \function.injective`) are validated
/// and taken as their underlying facts so downstream type checks can rely on them
/// without repeating them in `asserting:`.
fn assume_asserted_clause(
    clause: &Clause,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match clause {
        Clause::AllOf(group) => {
            for clause in &group.all_of.arguments {
                assume_asserted_clause(clause, context, path, locator, registry, event_log);
            }
        }
        Clause::Equivalently(group) => {
            for clause in &group.equivalently.arguments {
                assume_asserted_clause(clause, context, path, locator, registry, event_log);
            }
        }
        Clause::Expression(Expression {
            kind: ExpressionKind::BuiltinCommand(command),
            ..
        }) if matches!(format_chain(&command.chain).as_str(), "and" | "allOf") => {
            for clause in &parse_builtin_clause_arguments(
                command,
                &builtin_head_arguments(command),
                path,
                locator,
                event_log,
            ) {
                assume_asserted_clause(clause, context, path, locator, registry, event_log);
            }
            check_builtin_tail_names(command, &[], path, locator, event_log);
        }
        Clause::Expression(expression) if is_asserted_predicate_expression(expression) => {
            check_asserted_predicate_expression(
                expression, context, path, locator, registry, event_log,
            );
            if let Some(fact) = asserted_fact_from_expression(expression, context) {
                let fact = context.normalize_fact(&fact);
                context.add_fact(fact);
            }
        }
        _ => {
            assume_clause(clause, context, path, locator, registry, event_log);
        }
    }
}

fn is_asserted_predicate_expression(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. }
        | ExpressionKind::Labeled { expression, .. } => {
            is_asserted_predicate_expression(expression)
        }
        ExpressionKind::InfixSpecStatement { spec, .. } => spec.predicate,
        ExpressionKind::SpecPredicate(_)
        | ExpressionKind::IsPredicate { .. }
        | ExpressionKind::IsBuiltinPredicate { .. }
        | ExpressionKind::IsRefinedPredicate { .. } => true,
        _ => false,
    }
}

fn check_asserted_predicate_expression(
    expression: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. }
        | ExpressionKind::Labeled { expression, .. } => check_asserted_predicate_expression(
            expression, context, path, locator, registry, event_log,
        ),
        ExpressionKind::IsBuiltinPredicate { subject, ty } => {
            check_variadic_operand(subject, context, path, locator, registry, event_log);
            check_type_expression(ty, context, path, locator, registry, event_log);
        }
        _ => check_expression(expression, context, path, locator, registry, event_log),
    }
}

/// The fact an `asserting:`, `assuming:`, or `suchThat:` item states. Like
/// [`fact_from_expression_in_context`], but predicate questions (`A \:subset?:/ B`,
/// `x "in"? X`, `A is? \set`, `P is? \\statement`, `f is? \function.injective`)
/// yield their underlying facts rather than being ignored as mere predicates.
fn asserted_fact_from_expression(
    expression: &Expression,
    context: &TypeContext,
) -> Option<TypeFact> {
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. }
        | ExpressionKind::Labeled { expression, .. } => {
            asserted_fact_from_expression(expression, context)
        }
        ExpressionKind::InfixSpecStatement { left, spec, right } => {
            fact_from_infix_spec_statement_in_context(left, spec, right, context)
        }
        ExpressionKind::SpecPredicate(statement) => Some(TypeFact::Spec {
            subject: key_for_expression(&statement.subject),
            operator: statement.operator.clone(),
            target: statement.name.clone(),
        }),
        ExpressionKind::IsPredicate { subject, command } => fact_from_type_assertion_in_context(
            subject,
            &TypeExpression::Command(command.clone()),
            context,
        ),
        ExpressionKind::IsBuiltinPredicate { subject, ty } => {
            fact_from_type_assertion_in_context(subject, ty, context)
        }
        _ => fact_from_expression_in_context(expression, context),
    }
}

fn declare_declares_target(target: &DeclaresTarget, context: &mut TypeContext) {
    match target {
        DeclaresTarget::Form(form) => declare_form_or_declaration(form, context),
        DeclaresTarget::Declaration(statement) => {
            declare_declaration_statement_subjects(statement, context)
        }
    }
}

fn declare_declares_target_checked(
    heading: &CommandHeader,
    target: &DeclaresTarget,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let header_symbols = header_symbols_set(heading);
    for symbol in declares_target_symbols_list(target) {
        if header_symbols.contains(&symbol) {
            continue;
        }
        context.introduce_symbol(&symbol, path, locator, event_log);
    }
    declare_declares_target(target, context);
}

fn declare_defines_target_checked(
    heading: &CommandHeader,
    statement: &DeclarationStatement,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let header_symbols = header_symbols_set(heading);
    for symbol in declaration_target_symbols_list(statement) {
        if header_symbols.contains(&symbol) {
            continue;
        }
        context.introduce_symbol(&symbol, path, locator, event_log);
    }
    declare_declaration_statement_subjects(statement, context);
}

fn declare_refines_target_checked(
    heading: &CommandHeader,
    statement: &DeclarationStatement,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let header_symbols = header_symbols_set(heading);
    for symbol in declaration_target_symbols_list(statement) {
        if header_symbols.contains(&symbol) {
            continue;
        }
        context.introduce_symbol(&symbol, path, locator, event_log);
    }
    declare_declaration_statement_subjects(statement, context);
}

fn check_declares_target(
    declares: &DeclaresSection,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match &declares.argument {
        DeclaresTarget::Form(form) => {
            check_form_or_declaration(form, context, path, locator, event_log);
        }
        DeclaresTarget::Declaration(statement) => {
            check_declaration_statement(statement, context, path, locator, registry, event_log);
        }
    }
    if let Some(via) = &declares.via {
        check_form_or_declaration(via, context, path, locator, event_log);
    }
}

fn check_optional_extends(
    extends: &Option<ExtendsSection>,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(extends) = extends else {
        return;
    };
    for item in &extends.arguments {
        check_declaration_statement(&item.statement, context, path, locator, registry, event_log);
        if let Some(via) = &item.via {
            check_form_or_declaration(via, context, path, locator, event_log);
        }
    }
}

fn assume_declares_function_type(
    target: &DeclaresTarget,
    specifies: &Option<DeclaresSpecifiesSection>,
    context: &mut TypeContext,
) {
    if let Some(fact) = function_type_fact_from_declares(target, specifies.as_ref(), context) {
        context.add_fact(fact);
    }
}

fn assume_when_clauses<T>(
    section: &Option<T>,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) where
    T: ClauseSection,
{
    if let Some(section) = section {
        for clause in section.clauses() {
            assume_when_clause(clause, context, path, locator, registry, event_log);
        }
    }
}

fn assume_when_clause(
    clause: &Clause,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match clause {
        Clause::Declaration(statement) => {
            assume_declaration_statement(statement, context, path, locator, registry, event_log);
        }
        Clause::Expression(expression)
            if fact_from_expression_in_context(expression, context).is_some() =>
        {
            assume_fact_expression(expression, context, path, locator, registry, event_log);
            if let Some(fact) = fact_from_expression_in_context(expression, context) {
                context.add_fact(fact);
            }
        }
        Clause::Expression(Expression {
            kind: ExpressionKind::BuiltinCommand(command),
            ..
        }) => {
            assume_builtin_command_expression(command, context, path, locator, registry, event_log);
        }
        Clause::AllOf(group) => {
            for clause in &group.all_of.arguments {
                assume_when_clause(clause, context, path, locator, registry, event_log);
            }
        }
        Clause::Equivalently(group) => {
            for clause in &group.equivalently.arguments {
                assume_when_clause(clause, context, path, locator, registry, event_log);
            }
        }
        _ => {
            check_clause(clause, context, path, locator, registry, event_log);
            collect_clause_assumptions(clause, context);
        }
    }
}

fn validate_when_section<T>(
    section: &Option<T>,
    parameters: &WhenParameters,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) where
    T: ClauseSection,
{
    let mut covered_parameters = HashSet::new();
    if let Some(section) = section {
        for clause in section.clauses() {
            validate_when_clause(
                clause,
                parameters,
                &mut covered_parameters,
                path,
                locator,
                event_log,
            );
        }
    }

    let mut missing_parameters = parameters
        .required
        .iter()
        .filter(|parameter| !covered_parameters.contains(*parameter))
        .cloned()
        .collect::<Vec<_>>();
    missing_parameters.sort();
    for parameter in missing_parameters {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&parameter),
            format!("Missing `when:` requirement for parameter `{parameter}`"),
        );
    }
}

/// The header parameters a `Declares` group's `when:` may constrain.
///
/// A spec-infix heading such as `[A \:subset:/ B]` is sugar for a command whose
/// left operand is the symbol being defined, so `A` is excluded: what `A` is
/// belongs on the `Declares:` target, and `when:` says only what a *use* of the
/// command requires of the remaining operands.
fn declares_when_parameters(group: &DeclaresGroup) -> WhenParameters {
    let mut parameters = header_when_parameters(&group.heading);
    if let Some(subject) = described_spec_infix_subject(&group.heading, &group.declares.argument) {
        parameters.required.remove(&subject);
        parameters.allowed.remove(&subject);
        parameters.described = Some(subject);
    }
    parameters
}

fn declares_when_parameters_from_usage(group: &DeclaresGroup) -> WhenParameters {
    let mut parameters = declares_when_parameters(group);
    let described_spec_infix_subject = parameters.described.clone();
    // Components of a destructuring parameter are typed from the parameter's own
    // type, so using them in the body must not turn them into `when:`-required
    // parameters.
    let destructured_components = header_destructured_component_names(&group.heading);
    let variadic_auxiliary_names = header_variadic_parameters(&group.heading)
        .into_iter()
        .flat_map(variadic_parameter_auxiliary_names)
        .collect::<HashSet<_>>();
    for name in declares_used_names(group) {
        if described_spec_infix_subject.as_ref() == Some(&name) {
            continue;
        }
        if destructured_components.contains(&name) {
            continue;
        }
        if variadic_auxiliary_names.contains(&name) {
            continue;
        }
        if parameters.allowed.contains(&name) {
            parameters.require(name);
        }
    }
    parameters
}

fn refines_when_parameters(group: &RefinesGroup) -> WhenParameters {
    let mut parameters = header_when_parameters(&group.heading);
    if let CommandHeader::InfixSpec(header) = &group.heading
        && header.refinement.is_some()
    {
        let subject = form_or_declaration_subject_key(&header.left);
        if subject == primary_subject_key(&group.refines.argument.subject) {
            parameters.required.remove(&subject);
            parameters.allowed.remove(&subject);
            parameters.described = Some(subject);
        }
    }
    parameters
}

fn refines_when_parameters_from_usage(group: &RefinesGroup) -> WhenParameters {
    refines_when_parameters(group)
}

/// Names of every component of a named destructuring parameter `M ::= (X, *)` in
/// the header, e.g. `{X, *}`.
fn header_destructured_component_names(header: &CommandHeader) -> HashSet<String> {
    let mut components = HashSet::new();
    for form in header_parameter_forms(header) {
        if let FormOrDeclarationKind::TupleDeclaration {
            name: Some(_),
            form: tuple,
        } = &form.kind
        {
            collect_tuple_form_when_parameters(tuple, &mut components);
        }
    }
    components
}

fn described_spec_infix_subject(
    heading: &CommandHeader,
    described: &DeclaresTarget,
) -> Option<String> {
    let CommandHeader::InfixSpec(header) = heading else {
        return None;
    };
    let subject = form_or_declaration_subject_key(&header.left);
    if subject == described_target_subject_key(described) {
        Some(subject)
    } else {
        None
    }
}

/// The subject name of a form or declaration — the destructuring name `H` for
/// `H ::= (X1, *_1, e1)`, or the whole key when the form has no primary name.
/// Matches [`described_target_subject_key`] so a spec-infix heading's left
/// operand and the `Declares:` argument compare on the same footing.
fn form_or_declaration_subject_key(form: &FormOrDeclaration) -> String {
    primary_form_name(form).unwrap_or_else(|| key_for_form_or_declaration(form))
}

fn declares_used_names(group: &DeclaresGroup) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    collect_extends_clause_names(&group.declares, group.extends.as_ref(), &mut names);
    if let Some(specifies) = &group.specifies {
        for item in &specifies.arguments {
            collect_is_or_via_names(item, &mut names);
        }
    }
    if let Some(satisfies) = &group.satisfies {
        for clause in &satisfies.arguments {
            collect_clause_names(clause, &mut names);
        }
    }
    names
}

fn validate_declares_target_symbol_specifications(
    group: &DeclaresGroup,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    validate_declares_specifies_via_views(group, context, path, locator, registry, event_log);
    let mut covered = BTreeSet::new();
    covered.insert(described_target_subject_key(&group.declares.argument));
    collect_declares_mapping_alias_names(&group.declares.argument, &mut covered);
    collect_using_covered_symbols(&group.using, &mut covered);
    collect_valid_when_covered_symbols(&group.when, &declares_when_parameters(group), &mut covered);
    collect_specifies_covered_symbols(&group.specifies, &mut covered);
    if let DeclaresTarget::Declaration(statement) = &group.declares.argument {
        collect_declaration_statement_covered_symbols(statement, &mut covered);
    }
    collect_extends_clause_covered_symbols(&group.declares, group.extends.as_ref(), &mut covered);
    let symbols = declares_target_symbols(&group.declares.argument);
    validate_target_symbol_specifications(&symbols, &covered, path, locator, event_log);
    validate_single_symbol_specification(
        group, &symbols, context, path, locator, registry, event_log,
    );
}

/// Validates the literal component slices used by `specifies:` subtype views.
/// Every entry must name an existing `Declares:` tuple component verbatim; a
/// view cannot compute a component, rename it, or repeat it.
fn validate_declares_specifies_via_views(
    group: &DeclaresGroup,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let declared = declares_target_component_names(&group.declares.argument);
    let declared_set = declared.iter().cloned().collect::<BTreeSet<_>>();
    let described = described_target_subject_key(&group.declares.argument);
    let Some(specifies) = &group.specifies else {
        return;
    };
    for item in &specifies.arguments {
        validate_is_or_via_view(
            item,
            &declared_set,
            &described,
            context,
            path,
            locator,
            registry,
            event_log,
        );
    }
}

fn validate_is_or_via_view(
    item: &IsOrViaItem,
    declared: &BTreeSet<String>,
    described: &str,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let statement = match item {
        IsOrViaItem::IsVia(statement) => statement,
        IsOrViaItem::Labeled { item, .. } => {
            return validate_is_or_via_view(
                item, declared, described, context, path, locator, registry, event_log,
            );
        }
        IsOrViaItem::Declaration(_) | IsOrViaItem::Have(_) => return,
    };

    let subject = primary_subject_key(&statement.is_statement.subject);
    if subject != described {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&subject),
            format!(
                "A `specifies:` subtype view must describe `{described}`, but this item describes `{subject}`"
            ),
        );
    }

    let Some(names) = exact_via_component_names(&statement.via) else {
        emit_error(
            event_log,
            path,
            None,
            "A `specifies:` `via` view must contain only symbols from the `Declares:` tuple exactly as written",
        );
        return;
    };

    let mut seen = BTreeSet::new();
    for name in &names {
        if !declared.contains(name) {
            emit_error(
                event_log,
                path,
                locator.locate_symbol(name),
                format!(
                    "Symbol `{name}` in a `specifies:` `via` view is not a component of the `Declares:` tuple"
                ),
            );
        }
        if !seen.insert(name.clone()) {
            emit_error(
                event_log,
                path,
                locator.locate_symbol(name),
                format!("A `specifies:` `via` view cannot repeat target symbol `{name}`"),
            );
        }
    }

    if matches!(
        &statement.via.kind,
        FormOrDeclarationKind::TupleDeclaration { .. }
    ) && let Some(info) =
        component_type_info_for_via(&statement.is_statement.ty, context, registry)
        && info.component_types.len() != names.len()
    {
        emit_error(
            event_log,
            path,
            None,
            format!(
                "The subtype in a `specifies:` item has {} components, but its `via` view names {}",
                info.component_types.len(),
                names.len()
            ),
        );
    }
}

fn exact_via_component_names(via: &FormOrDeclaration) -> Option<Vec<String>> {
    match &via.kind {
        FormOrDeclarationKind::Name(name) => Some(vec![name.clone()]),
        FormOrDeclarationKind::TupleDeclaration { name: None, form } => form
            .elements
            .iter()
            .map(|element| match element {
                TupleFormElement::Form(FormOrDeclaration {
                    kind: FormOrDeclarationKind::Name(name),
                    ..
                }) => Some(name.clone()),
                TupleFormElement::Operator(operator) => Some(operator.text.clone()),
                TupleFormElement::Form(_) => None,
            })
            .collect(),
        FormOrDeclarationKind::MappingParameter { .. }
        | FormOrDeclarationKind::FunctionDeclaration { .. }
        | FormOrDeclarationKind::TupleDeclaration { name: Some(_), .. }
        | FormOrDeclarationKind::SetDeclaration { .. }
        | FormOrDeclarationKind::InfixOperator { .. }
        | FormOrDeclarationKind::PrefixOperator { .. }
        | FormOrDeclarationKind::PostfixOperator { .. } => None,
    }
}

/// A function declaration alias names the same mapping as the function form,
/// so either name covers the other without requiring a second specification.
fn collect_declares_mapping_alias_names(target: &DeclaresTarget, covered: &mut BTreeSet<String>) {
    if let Some((alias, mapping)) = declares_target_mapping_alias(target) {
        covered.insert(alias);
        covered.insert(mapping);
    }
}

/// The two names an aliased mapping target goes by — the alias `X` and the
/// mapping's own name `x` in `X ::= x(i_)`.
///
/// A target that names the type it extends splits the two across the
/// declaration's subject and expansion; one that does not keeps them together in
/// a single named function declaration.
fn declares_target_mapping_alias(target: &DeclaresTarget) -> Option<(String, String)> {
    match target {
        DeclaresTarget::Form(FormOrDeclaration {
            kind:
                FormOrDeclarationKind::FunctionDeclaration {
                    name: Some(name),
                    form,
                },
            ..
        }) => Some((name.clone(), form.name.clone())),
        DeclaresTarget::Declaration(statement) => {
            let subject = is_subject_first_form(&statement.subject)?;
            // `X ::= x(i_) ::= y_` keeps both names in the subject.
            if let FormOrDeclarationKind::FunctionDeclaration {
                name: Some(name),
                form,
            } = &subject.kind
            {
                return Some((name.clone(), form.name.clone()));
            }
            // `X ::= x(i_) is …` splits the alias `X` from the mapping `x(i_)`.
            let alias = primary_form_name(subject)?;
            let expansion = is_subject_first_form(statement.expansion.as_ref()?)?;
            let FormOrDeclarationKind::FunctionDeclaration { form, .. } = &expansion.kind else {
                return None;
            };
            Some((alias, form.name.clone()))
        }
        _ => None,
    }
}

fn validate_defines_target_symbol_specifications(
    group: &DefinesGroup,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut covered = BTreeSet::new();
    let mut assigned = HashSet::new();
    collect_using_covered_symbols(&group.using, &mut covered);
    collect_valid_when_covered_symbols(
        &group.when,
        &header_when_parameters(&group.heading),
        &mut covered,
    );
    if declaration_states_type_with_registry(&group.defines.argument, registry) {
        collect_is_subject_covered_symbols(&group.defines.argument.subject, &mut covered);
    }
    collect_direct_defines_bindings(
        &group.defines.argument,
        &mut covered,
        &mut assigned,
        path,
        locator,
        event_log,
    );
    collect_expresses_bindings(
        &group.expresses,
        &mut covered,
        &mut assigned,
        path,
        locator,
        event_log,
    );
    collect_specifies_bindings(
        &group.specifies,
        &mut covered,
        &mut assigned,
        path,
        locator,
        event_log,
    );
    // A destructuring subject is determined by its components, so once `specifies:`
    // supplies each of them the subject itself needs no separate definition.
    if group.specifies.is_some()
        && let Some(expansion) = &group.defines.argument.expansion
    {
        let mut components = BTreeSet::new();
        collect_is_subject_target_symbols(expansion, &mut components);
        if !components.is_empty() && components.iter().all(|name| covered.contains(name)) {
            covered.extend(declaration_subject_keys(&group.defines.argument));
        }
    }

    // The `Defines:` value is assigned but states no type — e.g. a bare `X := {…}`
    // with no `is`, no top-level `\ty@value` build, and not assigned from a `Defines:`
    // command value. Report that precisely (and mark the targets covered so the
    // generic "missing definition" message does not also fire).
    if group.defines.argument.definition.is_some()
        && !declaration_states_type_with_registry(&group.defines.argument, registry)
        && group.specifies.is_none()
    {
        for symbol in declaration_target_symbols(&group.defines.argument) {
            if covered.insert(symbol.clone()) {
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(&symbol),
                    format!(
                        "`Defines:` target `{symbol}` must state its type: use `... is <type>` \
                         or a top-level `\\...@...` coercion (e.g. `\\set@{{...}}`)"
                    ),
                );
            }
        }
    }

    let symbols = declaration_target_symbols(&group.defines.argument);
    validate_defines_target_symbol_bindings(&symbols, &covered, path, locator, event_log);
}

/// Records the symbols a `specifies:` section accounts for.
///
/// A `:=` item defines its subject outright. A specification item (`N is \set`)
/// also counts: in an abstract declaration the symbol is deliberately left for a
/// `Realizes:`, and in a concrete one the missing value is reported precisely by
/// [`validate_concrete_specifies_items`] rather than as a bare missing definition.
fn collect_specifies_bindings(
    specifies: &Option<DefinesSpecifiesSection>,
    covered: &mut BTreeSet<String>,
    assigned: &mut HashSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    for statement in specifies_statements(specifies) {
        if statement.definition.is_some() {
            // A `specifies:` item names one symbol and gives it a value, so its
            // subject is the binding; a destructuring item also binds the parts
            // its value supplies.
            let symbols = if statement.expansion.is_some() {
                direct_definition_binding_symbols(statement)
            } else {
                declaration_subject_keys(statement)
            };
            for symbol in symbols {
                record_defines_binding(&symbol, covered, assigned, path, locator, event_log);
            }
            continue;
        }
        if statement.relation.is_some() {
            covered.extend(declaration_subject_keys(statement));
        }
    }
}

fn validate_refines_target_symbol_specifications(
    group: &RefinesGroup,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut covered = BTreeSet::new();
    covered.insert(primary_subject_key(&group.refines.argument.subject));
    if let Some(expansion) = &group.refines.argument.expansion {
        collect_is_subject_covered_symbols(expansion, &mut covered);
    }
    collect_using_covered_symbols(&group.using, &mut covered);
    collect_valid_when_covered_symbols(&group.when, &refines_when_parameters(group), &mut covered);
    if let Some(specifies) = &group.specifies {
        collect_declaration_statement_covered_symbols(&specifies.argument, &mut covered);
    }
    // A `Refines:` refines a base type that describes the same form, so any
    // symbol the base type already declares (its operator or components) is
    // inherited and need not be respecified here. For `\(associative)::binary
    // .operation:on{X}` refining `\binary.operation:on{X}`, the base's
    // `Declares: x_ * y_ is \function:...` covers `*`.
    collect_refines_base_specified_symbols(&group.heading, registry, &mut covered);
    validate_declaration_target_symbol_specifications(
        &group.refines.argument,
        &covered,
        path,
        locator,
        event_log,
    );
}

/// Adds to `covered` every symbol that the base type refined by `heading`
/// already declares — the subjects of the base type's own extended-type and
/// `specifies:` facts (recorded as type-extension rules) and its described
/// components.
fn collect_refines_base_specified_symbols(
    heading: &CommandHeader,
    registry: &SignatureRegistry,
    covered: &mut BTreeSet<String>,
) {
    let CommandHeader::Refined(_) = heading else {
        return;
    };
    for header_shape in shapes_for_header(heading) {
        let Some((_, base_signature)) = refined_header_base_type_fact_parts(&header_shape) else {
            continue;
        };
        for rule in &registry.extension_rules {
            if rule.subtype_signature == base_signature {
                covered.insert(rule.subject.clone());
            }
        }
        if let Some(info) = registry.type_infos.get(&base_signature) {
            for fact in &info.component_types {
                covered.insert(fact_subject(fact).to_string());
            }
        }
    }
}

fn validate_declaration_target_symbol_specifications(
    statement: &DeclarationStatement,
    covered: &BTreeSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let symbols = declaration_target_symbols(statement);
    validate_target_symbol_specifications(&symbols, covered, path, locator, event_log);
}

fn validate_single_symbol_specification(
    group: &DeclaresGroup,
    symbols: &BTreeSet<String>,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut sites = Vec::new();

    let extends_source = if group.extends.is_some() {
        "an `extends:` clause"
    } else {
        "the `Declares:` target"
    };
    let mut extended = BTreeSet::new();
    let mut extended_facts = Vec::new();
    for clause in extends_clauses(&group.declares, group.extends.as_ref()) {
        collect_is_subject_covered_symbols(&clause.statement.subject, &mut extended);
        if let Some(via) = clause.via {
            collect_form_or_declaration_target_symbols(via, &mut extended);
        }
        extended_facts.extend(facts_from_extends_clause_in_context(clause, context));
        extended_facts.extend(facts_from_extends_via(clause, context, registry));
    }
    sites.extend(extended.into_iter().map(|symbol| TargetSpecificationSite {
        facts: facts_for_subject(&extended_facts, &symbol),
        symbol,
        source: extends_source,
        subtype_view: false,
    }));

    if let Some(specifies) = &group.specifies {
        for item in &specifies.arguments {
            let mut item_symbols = BTreeSet::new();
            collect_is_or_via_site_symbols(item, &mut item_symbols);
            let mut item_facts = facts_from_is_or_via_item_in_context(item, context);
            item_facts.extend(facts_from_is_or_via_views(item, context, registry));
            let subtype_view = is_or_via_item_is_subtype_view(item);
            sites.extend(
                item_symbols
                    .into_iter()
                    .map(|symbol| TargetSpecificationSite {
                        facts: facts_for_subject(&item_facts, &symbol),
                        symbol,
                        source: "`specifies:`",
                        subtype_view,
                    }),
            );
        }
    }

    let mut first: HashMap<String, TargetSpecificationSite> = HashMap::new();
    for site in sites {
        if !symbols.contains(&site.symbol) {
            continue;
        }
        match first.get(&site.symbol) {
            None => {
                first.insert(site.symbol.clone(), site);
            }
            Some(previous) => {
                if site.subtype_view && previous.subtype_view {
                    if specification_facts_match(&site.facts, &previous.facts) {
                        continue;
                    }
                    emit_error(
                        event_log,
                        path,
                        locator.locate_symbol(&site.symbol),
                        format!(
                            "Conflicting subtype specifications for target symbol `{}`; overlapping `via` views must assign it exactly the same type",
                            site.symbol
                        ),
                    );
                    continue;
                }
                if is_additive_refinement(&site, previous) {
                    continue;
                }
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(&site.symbol),
                    format!(
                        "Duplicate specification for target symbol `{}`; it is already specified by {}",
                        site.symbol, previous.source
                    ),
                );
            }
        }
    }
}

fn collect_is_or_via_site_symbols(item: &IsOrViaItem, symbols: &mut BTreeSet<String>) {
    match item {
        IsOrViaItem::IsVia(statement) => {
            collect_form_or_declaration_target_symbols(&statement.via, symbols)
        }
        IsOrViaItem::Declaration(statement) => {
            collect_declaration_statement_covered_symbols(statement, symbols)
        }
        IsOrViaItem::Have(group) => {
            for statement in have_group_declarations(group) {
                collect_declaration_statement_covered_symbols(statement, symbols);
            }
        }
        IsOrViaItem::Labeled { item, .. } => collect_is_or_via_site_symbols(item, symbols),
    }
}

fn is_or_via_item_is_subtype_view(item: &IsOrViaItem) -> bool {
    match item {
        IsOrViaItem::IsVia(_) => true,
        IsOrViaItem::Labeled { item, .. } => is_or_via_item_is_subtype_view(item),
        IsOrViaItem::Declaration(_) | IsOrViaItem::Have(_) => false,
    }
}

fn specification_facts_match(current: &[TypeFact], previous: &[TypeFact]) -> bool {
    !current.is_empty()
        && current.len() == previous.len()
        && current.iter().all(|fact| previous.contains(fact))
}

fn facts_for_subject(facts: &[TypeFact], subject: &str) -> Vec<TypeFact> {
    facts
        .iter()
        .filter(|fact| fact_subject(fact) == subject)
        .cloned()
        .collect()
}

/// A refined type is an additive specification of its base type, not a second
/// definition of the symbol's type. Thus `* is \(associative)::binary.operation`
/// may follow an inherited `* is \binary.operation`, while a plain or refined
/// specification based on another type remains a duplicate.
fn is_additive_refinement(
    current: &TargetSpecificationSite,
    previous: &TargetSpecificationSite,
) -> bool {
    !current.facts.is_empty()
        && current.facts.iter().all(|fact| {
            let TypeFact::RefinedIs {
                subject,
                base_signature,
                ..
            } = fact
            else {
                return false;
            };
            previous
                .facts
                .iter()
                .any(|previous_fact| match previous_fact {
                    TypeFact::Is {
                        subject: previous_subject,
                        signature,
                        ..
                    } => previous_subject == subject && signature == base_signature,
                    TypeFact::RefinedIs {
                        subject: previous_subject,
                        base_signature: previous_base_signature,
                        ..
                    } => previous_subject == subject && previous_base_signature == base_signature,
                    _ => false,
                })
        })
}

fn validate_target_symbol_specifications(
    symbols: &BTreeSet<String>,
    covered: &BTreeSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    for symbol in symbols {
        if covered.contains(symbol) {
            continue;
        }
        emit_error(
            event_log,
            path,
            locator.locate_symbol(symbol),
            format!(
                "Missing specification for target symbol `{symbol}`; specify it directly or through the type the `Declares:` target extends"
            ),
        );
    }
}

fn validate_defines_target_symbol_bindings(
    symbols: &BTreeSet<String>,
    covered: &BTreeSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    for symbol in symbols {
        if covered.contains(symbol) {
            continue;
        }
        emit_error(
            event_log,
            path,
            locator.locate_symbol(symbol),
            format!(
                "Missing definition for target symbol `{symbol}`; assign it with `:=` in `Defines:` or top-level `expresses:`"
            ),
        );
    }
}

fn collect_direct_defines_bindings(
    statement: &DeclarationStatement,
    covered: &mut BTreeSet<String>,
    assigned: &mut HashSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    for symbol in direct_definition_binding_symbols(statement) {
        record_defines_binding(&symbol, covered, assigned, path, locator, event_log);
    }
}

fn collect_expresses_bindings(
    expresses: &Option<ExpressesSection>,
    covered: &mut BTreeSet<String>,
    assigned: &mut HashSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let Some(expresses) = expresses else {
        return;
    };
    for clause in &expresses.arguments {
        let Clause::Declaration(statement) = clause else {
            continue;
        };
        if statement.definition.is_none()
            || statement.expansion.is_some()
            || statement.relation.is_some()
        {
            continue;
        }
        for symbol in declaration_subject_keys(statement) {
            record_defines_binding(&symbol, covered, assigned, path, locator, event_log);
        }
    }
}

fn record_defines_binding(
    symbol: &str,
    covered: &mut BTreeSet<String>,
    assigned: &mut HashSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    covered.insert(symbol.to_owned());
    if assigned.insert(symbol.to_owned()) {
        return;
    }
    emit_error(
        event_log,
        path,
        locator.locate_symbol(symbol),
        format!(
            "Duplicate definition for target symbol `{symbol}`; a symbol can have at most one `:=` in a `Defines:` item"
        ),
    );
}

fn direct_definition_binding_symbols(statement: &DeclarationStatement) -> Vec<String> {
    let (Some(expansion), Some(definition)) = (&statement.expansion, &statement.definition) else {
        return Vec::new();
    };
    let symbols = is_subject_binding_symbols(expansion);
    if symbols.is_empty() {
        return Vec::new();
    }
    if symbols.len() == 1 || expression_binding_value_count(definition) == symbols.len() {
        symbols
    } else {
        Vec::new()
    }
}

fn is_subject_binding_symbols(subject: &IsSubject) -> Vec<String> {
    let mut symbols = BTreeSet::new();
    collect_is_subject_target_symbols(subject, &mut symbols);
    symbols.into_iter().collect()
}

fn expression_binding_value_count(expression: &Expression) -> usize {
    match &expression.kind {
        ExpressionKind::Tuple(elements) => elements
            .iter()
            .map(|element| match element {
                TupleExpressionElement::Expression(expression) => {
                    expression_binding_value_count(expression)
                }
                TupleExpressionElement::Operator(_) => 1,
            })
            .sum(),
        _ => 1,
    }
}

fn collect_using_covered_symbols(using: &Option<UsingSection>, covered: &mut BTreeSet<String>) {
    if let Some(using) = using {
        for statement in &using.arguments {
            collect_declaration_statement_covered_symbols(statement, covered);
        }
    }
}

fn collect_specifies_covered_symbols(
    specifies: &Option<DeclaresSpecifiesSection>,
    covered: &mut BTreeSet<String>,
) {
    if let Some(specifies) = specifies {
        for item in &specifies.arguments {
            collect_is_or_via_covered_symbols(item, covered);
        }
    }
}

/// Adds the symbols the definition specifies through the types it extends: each
/// clause's subject, and every symbol of its `via` view (whose types the
/// extended type supplies).
fn collect_extends_clause_covered_symbols(
    declares: &DeclaresSection,
    extends: Option<&ExtendsSection>,
    covered: &mut BTreeSet<String>,
) {
    for clause in extends_clauses(declares, extends) {
        collect_declaration_statement_covered_symbols(clause.statement, covered);
        if let Some(via) = clause.via {
            collect_form_or_declaration_target_symbols(via, covered);
        }
    }
}

fn collect_valid_when_covered_symbols<T>(
    section: &Option<T>,
    parameters: &WhenParameters,
    covered: &mut BTreeSet<String>,
) where
    T: ClauseSection,
{
    if let Some(section) = section {
        for clause in section.clauses() {
            collect_valid_when_clause_covered_symbols(clause, parameters, covered);
        }
    }
}

fn collect_valid_when_clause_covered_symbols(
    clause: &Clause,
    parameters: &WhenParameters,
    covered: &mut BTreeSet<String>,
) {
    match clause {
        Clause::Declaration(statement)
            if statement.expansion.is_none() && statement.definition.is_none() =>
        {
            match &statement.relation {
                Some(DeclarationRelation::Is(_))
                | Some(DeclarationRelation::Spec { .. })
                | Some(DeclarationRelation::InfixSpec { .. }) => {
                    for subject in declaration_subject_keys(statement) {
                        if parameters.allowed.contains(&subject) {
                            covered.insert(subject);
                        }
                    }
                }
                None => {}
            }
        }
        Clause::Expression(expression) => {
            for subject in when_expression_subjects(expression) {
                if parameters.allowed.contains(&subject) {
                    covered.insert(subject);
                }
            }
        }
        _ => {}
    }
}

fn when_expression_subjects(expression: &Expression) -> Vec<String> {
    match &expression.kind {
        ExpressionKind::IsType { subject, .. } => vec![key_for_expression(subject)],
        ExpressionKind::SpecStatement(statement) => {
            vec![key_for_expression(&statement.subject)]
        }
        ExpressionKind::InfixSpecStatement { left, spec, .. } if !spec.predicate => {
            vec![key_for_expression(left)]
        }
        _ => Vec::new(),
    }
}

fn collect_is_or_via_covered_symbols(item: &IsOrViaItem, covered: &mut BTreeSet<String>) {
    match item {
        IsOrViaItem::IsVia(statement) => {
            collect_is_subject_covered_symbols(&statement.is_statement.subject, covered);
            collect_form_or_declaration_target_symbols(&statement.via, covered);
        }
        IsOrViaItem::Declaration(statement) => {
            if statement.definition.is_some() {
                collect_is_subject_covered_symbols(&statement.subject, covered);
            } else {
                collect_declaration_statement_covered_symbols(statement, covered);
            }
        }
        IsOrViaItem::Have(group) => {
            for statement in have_group_declarations(group) {
                collect_declaration_statement_covered_symbols(statement, covered);
            }
        }
        IsOrViaItem::Labeled { item, .. } => {
            collect_is_or_via_covered_symbols(item, covered);
        }
    }
}

fn collect_declaration_statement_covered_symbols(
    statement: &DeclarationStatement,
    covered: &mut BTreeSet<String>,
) {
    // A definition covers (declares the type of) its target subject only when it
    // states that type explicitly: an `is`/`"op"` relation, or a top-level
    // `\ty@value` build (whose type is `\ty`). A bare definition — `X := {…}` with no
    // relation and no top-level build — states no type, so it leaves the subject
    // uncovered even when a type could otherwise be inferred (e.g. a collection
    // literal that is provably a set).
    if !declaration_states_type(statement) {
        return;
    }
    collect_is_subject_covered_symbols(&statement.subject, covered);
}

/// Whether a definition explicitly states the type of its subject: via an `is`/spec
/// relation, or a top-level `\ty@value` coercion.
fn declaration_states_type(statement: &DeclarationStatement) -> bool {
    statement.relation.is_some()
        || statement.definition.as_ref().is_some_and(|definition| {
            matches!(definition.kind, ExpressionKind::Coercion { .. })
                || expression_symbol_for_name(definition).is_some()
                || expression_is_symbolic_form_of(definition)
        })
}

/// Whether a declaration determines the type of its subject, either directly
/// (via `is`/spec or a top-level `\ty@value` coercion) or by assigning a
/// `Defines:`/`Realizes:` command expression (`Y := \cmd{...}` or
/// `Y := A \.op./ B`).
fn declaration_states_type_with_registry(
    statement: &DeclarationStatement,
    registry: &SignatureRegistry,
) -> bool {
    if declaration_states_type(statement) {
        return true;
    }
    let Some(definition) = statement.definition.as_ref() else {
        return false;
    };
    expression_is_defined_command_value(definition, registry)
}

fn expression_is_defined_command_value(
    expression: &Expression,
    registry: &SignatureRegistry,
) -> bool {
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            expression_is_defined_command_value(expression, registry)
        }
        ExpressionKind::Command(command) => {
            let shape = shape_for_command_expression(command);
            let signature = resolved_command_signature(&shape, registry);
            signature_is_defined_value(&signature, registry)
        }
        ExpressionKind::InfixCommand { command, .. } => {
            let shape = shape_for_infix_command(command);
            signature_is_defined_value(&shape.signature, registry)
        }
        _ => false,
    }
}

fn collect_is_subject_covered_symbols(subject: &IsSubject, covered: &mut BTreeSet<String>) {
    match &subject.kind {
        IsSubjectKind::Forms(forms) => {
            for form in forms {
                match form {
                    IsSubjectForm::Form(form) => {
                        collect_form_or_declaration_target_symbols(form, covered);
                    }
                    IsSubjectForm::Variadic(variadic) => {
                        covered.insert(variadic.name.clone());
                    }
                    IsSubjectForm::PlaceholderForm(_) => {}
                }
            }
        }
        IsSubjectKind::Operator(operator) => {
            covered.insert(operator.text.clone());
        }
    }
}

fn declaration_target_symbols(statement: &DeclarationStatement) -> BTreeSet<String> {
    let mut symbols = BTreeSet::new();
    collect_is_subject_target_symbols(&statement.subject, &mut symbols);
    if let Some(expansion) = &statement.expansion {
        collect_is_subject_target_symbols(expansion, &mut symbols);
    }
    symbols
}

/// Ordered component names of a tuple form, e.g. `(X, *)` -> `["X", "*"]`.
fn tuple_form_component_names(form: &TupleForm) -> Vec<String> {
    form.elements
        .iter()
        .map(|element| match element {
            TupleFormElement::Form(form) => {
                primary_form_name(form).unwrap_or_else(|| key_for_form_or_declaration(form))
            }
            TupleFormElement::Operator(operator) => operator.text.clone(),
        })
        .collect()
}

fn tuple_form_component_shapes(form: &TupleForm) -> Vec<TargetShape> {
    form.elements
        .iter()
        .map(|element| match element {
            TupleFormElement::Form(form) => form_shape(form),
            TupleFormElement::Operator(_) => TargetShape::Operator,
        })
        .collect()
}

/// The tuple form of a destructuring form-or-declaration `Name ::= (c1, ..., cn)`.
fn form_or_declaration_tuple_form(form: &FormOrDeclaration) -> Option<&TupleForm> {
    match &form.kind {
        FormOrDeclarationKind::TupleDeclaration { form, .. } => Some(form),
        _ => None,
    }
}

fn is_subject_first_form(subject: &IsSubject) -> Option<&FormOrDeclaration> {
    match &subject.kind {
        IsSubjectKind::Forms(forms) => forms.iter().find_map(|form| match form {
            IsSubjectForm::Form(form) => Some(form),
            IsSubjectForm::PlaceholderForm(_) | IsSubjectForm::Variadic(_) => None,
        }),
        IsSubjectKind::Operator(_) => None,
    }
}

/// Ordered component names of a describes target `Name ::= (c1, ..., cn)`, or an
/// empty vector when the target does not destructure a tuple.
fn declares_target_component_names(target: &DeclaresTarget) -> Vec<String> {
    declares_target_tuple_form(target)
        .map(tuple_form_component_names)
        .unwrap_or_default()
}

fn declares_target_component_shapes(target: &DeclaresTarget) -> Vec<TargetShape> {
    declares_target_tuple_form(target)
        .map(tuple_form_component_shapes)
        .unwrap_or_default()
}

fn declares_target_tuple_form(target: &DeclaresTarget) -> Option<&TupleForm> {
    match target {
        DeclaresTarget::Form(form) => form_or_declaration_tuple_form(form),
        DeclaresTarget::Declaration(statement) => is_subject_first_form(&statement.subject)
            .and_then(form_or_declaration_tuple_form)
            .or_else(|| {
                statement
                    .expansion
                    .as_ref()
                    .and_then(is_subject_first_form)
                    .and_then(form_or_declaration_tuple_form)
            }),
    }
}

fn declares_target_symbols(target: &DeclaresTarget) -> BTreeSet<String> {
    let mut symbols = BTreeSet::new();
    match target {
        DeclaresTarget::Form(form) => {
            collect_form_or_declaration_target_symbols(form, &mut symbols);
        }
        DeclaresTarget::Declaration(statement) => {
            symbols.extend(declaration_target_symbols(statement));
        }
    }
    symbols
}

fn collect_is_subject_target_symbols(subject: &IsSubject, symbols: &mut BTreeSet<String>) {
    match &subject.kind {
        IsSubjectKind::Forms(forms) => {
            for form in forms {
                match form {
                    IsSubjectForm::Form(form) => {
                        collect_form_or_declaration_target_symbols(form, symbols);
                    }
                    IsSubjectForm::Variadic(variadic) => {
                        symbols.insert(variadic.name.clone());
                    }
                    IsSubjectForm::PlaceholderForm(_) => {}
                }
            }
        }
        IsSubjectKind::Operator(operator) => {
            symbols.insert(operator.text.clone());
        }
    }
}

fn collect_form_or_declaration_target_symbols(
    form: &FormOrDeclaration,
    symbols: &mut BTreeSet<String>,
) {
    match &form.kind {
        FormOrDeclarationKind::Name(name) => {
            symbols.insert(name.clone());
        }
        FormOrDeclarationKind::MappingParameter { selector, .. } => {
            symbols.insert(selector.name().to_owned());
        }
        FormOrDeclarationKind::FunctionDeclaration { name, form } => {
            if let Some(name) = name {
                symbols.insert(name.clone());
            }
            symbols.insert(form.name.clone());
        }
        FormOrDeclarationKind::TupleDeclaration { name, form } => {
            if let Some(name) = name {
                symbols.insert(name.clone());
            }
            for element in &form.elements {
                match element {
                    TupleFormElement::Form(form) => {
                        collect_form_or_declaration_target_symbols(form, symbols);
                    }
                    TupleFormElement::Operator(operator) => {
                        symbols.insert(operator.text.clone());
                    }
                }
            }
        }
        FormOrDeclarationKind::SetDeclaration { name, .. } => {
            if let Some(name) = name {
                symbols.insert(name.clone());
            }
        }
        FormOrDeclarationKind::InfixOperator { operator, .. }
        | FormOrDeclarationKind::PrefixOperator { operator, .. }
        | FormOrDeclarationKind::PostfixOperator { operator, .. } => {
            symbols.insert(operator.text.clone());
        }
    }
}

fn declaration_target_symbols_list(statement: &DeclarationStatement) -> Vec<String> {
    let mut symbols = Vec::new();
    collect_is_subject_target_symbols_list(&statement.subject, &mut symbols);
    if let Some(expansion) = &statement.expansion {
        collect_is_subject_target_symbols_list(expansion, &mut symbols);
    }
    symbols
}

fn declares_target_symbols_list(target: &DeclaresTarget) -> Vec<String> {
    match target {
        DeclaresTarget::Form(form) => form_or_declaration_target_symbols_list(form),
        DeclaresTarget::Declaration(statement) => declaration_target_symbols_list(statement),
    }
}

fn form_or_declaration_target_symbols_list(form: &FormOrDeclaration) -> Vec<String> {
    let mut symbols = Vec::new();
    collect_form_or_declaration_target_symbols_list(form, &mut symbols);
    symbols
}

fn collect_is_subject_target_symbols_list_only(subject: &IsSubject) -> Vec<String> {
    let mut symbols = Vec::new();
    collect_is_subject_target_symbols_list(subject, &mut symbols);
    symbols
}

fn collect_is_subject_target_symbols_list(subject: &IsSubject, symbols: &mut Vec<String>) {
    match &subject.kind {
        IsSubjectKind::Forms(forms) => {
            for form in forms {
                match form {
                    IsSubjectForm::Form(form) => {
                        collect_form_or_declaration_target_symbols_list(form, symbols);
                    }
                    IsSubjectForm::Variadic(variadic) => {
                        symbols.push(variadic.name.clone());
                    }
                    IsSubjectForm::PlaceholderForm(_) => {}
                }
            }
        }
        IsSubjectKind::Operator(operator) => {
            symbols.push(operator.text.clone());
        }
    }
}

fn collect_form_or_declaration_target_symbols_list(
    form: &FormOrDeclaration,
    symbols: &mut Vec<String>,
) {
    match &form.kind {
        FormOrDeclarationKind::Name(name) => {
            symbols.push(name.clone());
        }
        FormOrDeclarationKind::MappingParameter { selector, .. } => {
            symbols.push(selector.name().to_owned());
        }
        FormOrDeclarationKind::FunctionDeclaration { name, form } => {
            if let Some(name) = name {
                symbols.push(name.clone());
            }
            symbols.push(form.name.clone());
        }
        FormOrDeclarationKind::TupleDeclaration { name, form } => {
            if let Some(name) = name {
                symbols.push(name.clone());
            }
            for element in &form.elements {
                match element {
                    TupleFormElement::Form(form) => {
                        collect_form_or_declaration_target_symbols_list(form, symbols);
                    }
                    TupleFormElement::Operator(operator) => {
                        symbols.push(operator.text.clone());
                    }
                }
            }
        }
        FormOrDeclarationKind::SetDeclaration { name, form } => {
            if let Some(name) = name {
                symbols.push(name.clone());
            } else {
                collect_set_target_symbols_list(&form.target, symbols);
            }
        }
        FormOrDeclarationKind::InfixOperator { operator, .. }
        | FormOrDeclarationKind::PrefixOperator { operator, .. }
        | FormOrDeclarationKind::PostfixOperator { operator, .. } => {
            symbols.push(operator.text.clone());
        }
    }
}

fn collect_set_target_symbols_list(target: &SetTarget, symbols: &mut Vec<String>) {
    match &target.kind {
        SetTargetKind::Name(name) => symbols.push(name.clone()),
        SetTargetKind::PlaceholderForm(_) => {}
        SetTargetKind::Expression { .. } => {}
        SetTargetKind::Alias { name, target } | SetTargetKind::Introduction { name, target } => {
            symbols.push(name.clone());
            collect_set_target_symbols_list(target, symbols);
        }
        SetTargetKind::Function { name, arguments } => {
            symbols.push(name.clone());
            for arg in arguments {
                collect_set_target_symbols_list(arg, symbols);
            }
        }
        SetTargetKind::Tuple(elements) => {
            for element in elements {
                match element {
                    SetTargetElement::Target(target) => {
                        collect_set_target_symbols_list(target, symbols);
                    }
                    SetTargetElement::Operator(operator) => {
                        symbols.push(operator.text.clone());
                    }
                }
            }
        }
    }
}

fn introduce_declaration_statement_symbols(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    check_declaration_symbol_self_reference(statement, context, path, locator, event_log);
    for symbol in declaration_target_symbols_list(statement) {
        context.introduce_symbol(&symbol, path, locator, event_log);
    }
}

fn header_symbols_set(header: &CommandHeader) -> HashSet<String> {
    let mut symbols = HashSet::new();
    for form in header_forms(header) {
        for symbol in form_or_declaration_target_symbols_list(form) {
            symbols.insert(symbol);
        }
    }
    for variadic in header_variadic_parameters(header) {
        symbols.insert(variadic.name.clone());
        for name in variadic_parameter_auxiliary_names(variadic) {
            symbols.insert(name);
        }
    }
    symbols
}

fn is_pure_spec_fact_statement(statement: &DeclarationStatement, context: &TypeContext) -> bool {
    if statement.definition.is_some() || statement.expansion.is_some() {
        return false;
    }
    match &statement.relation {
        Some(DeclarationRelation::InfixSpec { .. } | DeclarationRelation::Spec { .. }) => {
            let subjects = collect_is_subject_target_symbols_list_only(&statement.subject);
            !subjects.is_empty() && subjects.iter().all(|s| context.has_defined_symbol(s))
        }
        _ => false,
    }
}

fn introduce_given_statement_symbols(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    if is_pure_spec_fact_statement(statement, context) {
        return;
    }
    introduce_declaration_statement_symbols(statement, context, path, locator, event_log);
}

fn collect_clause_names(clause: &Clause, names: &mut BTreeSet<String>) {
    match clause {
        Clause::Not(group) => collect_clause_names(&group.not.argument, names),
        Clause::AllOf(group) => {
            for clause in &group.all_of.arguments {
                collect_clause_names(clause, names);
            }
        }
        Clause::Equivalently(group) => {
            for clause in &group.equivalently.arguments {
                collect_clause_names(clause, names);
            }
        }
        Clause::AnyOf(group) => {
            for clause in &group.any_of.arguments {
                collect_clause_names(clause, names);
            }
        }
        Clause::OneOf(group) => {
            for clause in &group.one_of.arguments {
                collect_clause_names(clause, names);
            }
        }
        Clause::Exists(group) => {
            for item in &group.exists.arguments {
                collect_binding_or_spec_names(item, names);
            }
            if let Some(such_that) = &group.such_that {
                for clause in &such_that.arguments {
                    collect_clause_names(clause, names);
                }
            }
        }
        Clause::ExistsUnique(group) => {
            for item in &group.exists_unique.arguments {
                collect_binding_or_spec_names(item, names);
            }
            if let Some(such_that) = &group.such_that {
                for clause in &such_that.arguments {
                    collect_clause_names(clause, names);
                }
            }
        }
        Clause::ForAll(group) => {
            for item in &group.for_all.arguments {
                collect_binding_or_spec_names(item, names);
            }
            if let Some(where_) = &group.where_ {
                for clause in &where_.arguments {
                    collect_clause_names(clause, names);
                }
            }
            for clause in &group.then.arguments {
                collect_clause_names(clause, names);
            }
        }
        Clause::Let(group) => {
            for item in &group.let_.arguments {
                collect_binding_or_spec_names(item, names);
            }
            if let Some(where_) = &group.where_ {
                for clause in &where_.arguments {
                    collect_clause_names(clause, names);
                }
            }
            for clause in &group.then.arguments {
                collect_clause_names(clause, names);
            }
        }
        Clause::If(group) => {
            for clause in &group.if_.arguments {
                collect_clause_names(clause, names);
            }
            for clause in &group.then.arguments {
                collect_clause_names(clause, names);
            }
        }
        Clause::Iff(group) => {
            for clause in &group.iff.arguments {
                collect_clause_names(clause, names);
            }
            for clause in &group.then.arguments {
                collect_clause_names(clause, names);
            }
        }
        Clause::Piecewise(group) => {
            for clause in &group.if_.arguments {
                collect_clause_names(clause, names);
            }
            for clause in &group.then.arguments {
                collect_clause_names(clause, names);
            }
            for branch in &group.else_if {
                for clause in &branch.else_if.arguments {
                    collect_clause_names(clause, names);
                }
                for clause in &branch.then.arguments {
                    collect_clause_names(clause, names);
                }
            }
            if let Some(else_) = &group.else_ {
                for clause in &else_.arguments {
                    collect_clause_names(clause, names);
                }
            }
        }
        Clause::Have(group) => collect_have_group_names(group, names),
        Clause::Declaration(statement) => collect_declaration_statement_names(statement, names),
        Clause::Expression(expression) => collect_expression_names(expression, names),
    }
}

fn collect_binding_or_spec_names(item: &BindingOrSpec, names: &mut BTreeSet<String>) {
    match item {
        BindingOrSpec::Declaration(statement) => {
            collect_declaration_statement_names(statement, names)
        }
    }
}

/// Collects the names the definition's subtype clauses reference — each clause's
/// subject, the type it extends, and its `via` view. A `Declares:` target's
/// destructuring and defining value are excluded: they are the shape of the
/// definition itself rather than a use of a symbol declared elsewhere.
fn collect_extends_clause_names(
    declares: &DeclaresSection,
    extends: Option<&ExtendsSection>,
    names: &mut BTreeSet<String>,
) {
    for clause in extends_clauses(declares, extends) {
        collect_is_subject_names(&clause.statement.subject, names);
        match &clause.statement.relation {
            Some(DeclarationRelation::Is(ty)) => collect_type_expression_names(ty, names),
            Some(DeclarationRelation::Spec { target, .. }) => {
                collect_expression_names(target, names);
            }
            Some(DeclarationRelation::InfixSpec { spec, target }) => {
                collect_infix_spec_names(spec, names);
                collect_expression_names(target, names);
            }
            None => {}
        }
        if let Some(via) = clause.via {
            collect_form_or_declaration_names(via, names);
        }
    }
}

fn collect_is_or_via_names(item: &IsOrViaItem, names: &mut BTreeSet<String>) {
    match item {
        IsOrViaItem::IsVia(statement) => {
            collect_is_subject_names(&statement.is_statement.subject, names);
            collect_type_expression_names(&statement.is_statement.ty, names);
            collect_form_or_declaration_names(&statement.via, names);
        }
        IsOrViaItem::Declaration(statement) => {
            collect_declaration_statement_names(statement, names)
        }
        IsOrViaItem::Have(group) => collect_have_group_names(group, names),
        IsOrViaItem::Labeled { item, .. } => collect_is_or_via_names(item, names),
    }
}

/// Collects the names referenced anywhere in a `have:` group.
fn collect_have_group_names(group: &HaveGroup, names: &mut BTreeSet<String>) {
    for clause in &group.have.arguments {
        collect_clause_names(clause, names);
    }
    if let Some(asserting) = &group.asserting {
        for clause in &asserting.arguments {
            collect_clause_names(clause, names);
        }
    }
    if let Some(section) = &group.by {
        for expression in &section.arguments {
            collect_expression_names(expression, names);
        }
    }
    if let Some(section) = &group.because {
        for item in &section.arguments {
            if let BecauseItem::Clause(clause) = item {
                collect_clause_names(clause, names);
            }
        }
    }
}

fn collect_declaration_statement_names(
    statement: &DeclarationStatement,
    names: &mut BTreeSet<String>,
) {
    collect_is_subject_names(&statement.subject, names);
    if let Some(expansion) = &statement.expansion {
        collect_is_subject_names(expansion, names);
    }
    if let Some(definition) = &statement.definition {
        collect_expression_names(definition, names);
    }
    match &statement.relation {
        Some(DeclarationRelation::Is(ty)) => collect_type_expression_names(ty, names),
        Some(DeclarationRelation::Spec { target, .. }) => {
            collect_expression_names(target, names);
        }
        Some(DeclarationRelation::InfixSpec { spec, target }) => {
            collect_infix_spec_names(spec, names);
            collect_expression_names(target, names);
        }
        None => {}
    }
}

fn collect_is_subject_names(subject: &IsSubject, names: &mut BTreeSet<String>) {
    match &subject.kind {
        IsSubjectKind::Forms(forms) => {
            for form in forms {
                match form {
                    IsSubjectForm::Form(form) => collect_form_or_declaration_names(form, names),
                    IsSubjectForm::PlaceholderForm(form) => {
                        collect_placeholder_form_names(form, names)
                    }
                    IsSubjectForm::Variadic(variadic) => {
                        names.insert(variadic.name.clone());
                        names.extend(variadic_parameter_auxiliary_names(variadic));
                    }
                }
            }
        }
        IsSubjectKind::Operator(operator) => {
            names.insert(operator.text.clone());
        }
    }
}

fn collect_form_or_declaration_names(form: &FormOrDeclaration, names: &mut BTreeSet<String>) {
    match &form.kind {
        FormOrDeclarationKind::Name(name) => {
            names.insert(name.clone());
        }
        FormOrDeclarationKind::MappingParameter { owner, selector } => {
            names.insert(owner.clone());
            names.insert(selector.name().to_owned());
        }
        FormOrDeclarationKind::FunctionDeclaration { name, form } => {
            if let Some(name) = name {
                names.insert(name.clone());
            }
            names.insert(form.name.clone());
            if let Some(placeholder) = &form.magnetic_placeholder {
                names.insert(placeholder.name.clone());
            }
            for placeholder in &form.placeholders {
                names.insert(placeholder.name.clone());
            }
            if let Some(parameter) = &form.variadic_parameter {
                names.insert(parameter.name.clone());
                if let Some(range) = &parameter.range {
                    names.insert(range.index.clone());
                    names.insert(range.length.clone());
                }
            }
        }
        FormOrDeclarationKind::TupleDeclaration { name, form } => {
            if let Some(name) = name {
                names.insert(name.clone());
            }
            for element in &form.elements {
                match element {
                    TupleFormElement::Form(form) => collect_form_or_declaration_names(form, names),
                    TupleFormElement::Operator(operator) => {
                        names.insert(operator.text.clone());
                    }
                }
            }
        }
        FormOrDeclarationKind::SetDeclaration { name, form } => {
            if let Some(name) = name {
                names.insert(name.clone());
            }
            collect_set_target_names(&form.target, names);
        }
        FormOrDeclarationKind::InfixOperator {
            left,
            operator,
            right,
        } => {
            names.insert(left.name.clone());
            names.insert(operator.text.clone());
            names.insert(right.name.clone());
        }
        FormOrDeclarationKind::PrefixOperator {
            operator,
            placeholder,
        } => {
            names.insert(operator.text.clone());
            names.insert(placeholder.name.clone());
        }
        FormOrDeclarationKind::PostfixOperator {
            placeholder,
            operator,
        } => {
            names.insert(placeholder.name.clone());
            names.insert(operator.text.clone());
        }
    }
}

fn collect_placeholder_form_names(form: &PlaceholderForm, names: &mut BTreeSet<String>) {
    match &form.kind {
        PlaceholderFormKind::Placeholder(placeholder) => {
            names.insert(placeholder.name.clone());
        }
        PlaceholderFormKind::Variadic(parameter) => {
            names.insert(parameter.name.clone());
            if let Some(range) = &parameter.range {
                names.insert(range.index.clone());
                names.insert(range.length.clone());
            }
        }
        PlaceholderFormKind::Function {
            placeholder,
            arguments,
        } => {
            names.insert(placeholder.name.clone());
            for argument in arguments {
                names.insert(argument.name.clone());
            }
        }
    }
}

fn collect_expression_names(expression: &Expression, names: &mut BTreeSet<String>) {
    match &expression.kind {
        ExpressionKind::Name(name) | ExpressionKind::InferredName(name) => {
            names.insert(name.clone());
        }
        ExpressionKind::VariadicSlice(slice) => {
            names.insert(slice.name.clone());
            names.extend(variadic_slice_referenced_names(slice));
        }
        ExpressionKind::VariadicAssignment { target, value } => {
            names.insert(target.name.clone());
            names.extend(variadic_slice_referenced_names(target));
            collect_expression_names(value, names);
        }
        ExpressionKind::FunctionCall { name, arguments } => {
            names.insert(name.clone());
            for argument in arguments {
                collect_expression_names(argument, names);
            }
        }
        ExpressionKind::FunctionNamedCall { name, elements } => {
            names.insert(name.clone());
            for element in elements {
                match &element.lhs {
                    FunctionNamedExpressionElementLhs::Name(name) => {
                        names.insert(name.clone());
                    }
                    FunctionNamedExpressionElementLhs::SubsetCall(subset) => {
                        collect_subset_call_names(subset, names);
                    }
                }
                collect_expression_names(&element.expression, names);
            }
        }
        ExpressionKind::MemberCall {
            owner,
            name,
            arguments,
        } => {
            collect_expression_names(owner, names);
            names.insert(name.clone());
            for argument in arguments {
                collect_expression_names(argument, names);
            }
        }
        ExpressionKind::MemberAccess { owner, name } => {
            collect_expression_names(owner, names);
            names.insert(name.clone());
        }
        ExpressionKind::Tuple(elements) => {
            for element in elements {
                if let TupleExpressionElement::Expression(expression) = element {
                    collect_expression_names(expression, names);
                }
            }
        }
        ExpressionKind::Set(set) => collect_set_expression_names(set, names),
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            collect_expression_names(expression, names);
        }
        ExpressionKind::SubsetCall(subset) => collect_subset_call_names(subset, names),
        ExpressionKind::IndexedCall(call) => {
            names.insert(call.target.clone());
            for index in &call.indices {
                collect_expression_names(index, names);
            }
        }
        ExpressionKind::Command(command) => collect_command_expression_names(command, names),
        ExpressionKind::BuiltinCommand(command) => {
            if let Some(name) = extract_symbol_for_name(command) {
                names.insert(name);
            } else if let Some(arg) = extract_value_for_arg(command) {
                match arg {
                    ValueForArg::Name(name) | ValueForArg::SymbolFor(name) => {
                        names.insert(name);
                    }
                }
            } else if let Some(SymbolicFormArg::Expression(expression)) =
                extract_symbolic_form_arg(command)
            {
                collect_expression_names(&expression, names);
            }
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            collect_expression_names(left, names);
            collect_infix_command_names(command, names);
            collect_expression_names(right, names);
        }
        ExpressionKind::InfixSpecStatement { left, spec, right } => {
            collect_expression_names(left, names);
            collect_infix_spec_names(spec, names);
            collect_expression_names(right, names);
        }
        ExpressionKind::Prefix { expression, .. } | ExpressionKind::Postfix { expression, .. } => {
            collect_expression_names(expression, names);
        }
        ExpressionKind::Binary { left, right, .. } => {
            collect_expression_names(left, names);
            collect_expression_names(right, names);
        }
        ExpressionKind::SpecStatement(statement) | ExpressionKind::SpecPredicate(statement) => {
            collect_expression_names(&statement.subject, names);
            names.insert(statement.name.clone());
        }
        ExpressionKind::IsPredicate { subject, command }
        | ExpressionKind::IsNotPredicate { subject, command } => {
            collect_expression_names(subject, names);
            collect_command_expression_names(command, names);
        }
        ExpressionKind::IsBuiltinPredicate { subject, ty }
        | ExpressionKind::IsNotBuiltinPredicate { subject, ty }
        | ExpressionKind::IsType { subject, ty } => {
            collect_expression_names(subject, names);
            collect_type_expression_names(ty, names);
        }
        ExpressionKind::Coercion { ty, value, .. } => {
            collect_type_expression_names(ty, names);
            collect_expression_names(value, names);
        }
        ExpressionKind::IsRefinedPredicate { subject, command }
        | ExpressionKind::IsNotRefinedPredicate { subject, command } => {
            collect_expression_names(subject, names);
            collect_refined_command_expression_names(command, names);
        }
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => {
            collect_expression_names(subject, names);
            collect_expression_names(collection, names);
        }
        ExpressionKind::FreshFor { symbol, target } => {
            collect_expression_names(symbol, names);
            collect_expression_names(target, names);
        }
        ExpressionKind::SpecStatementExpr {
            subject, target, ..
        } => {
            collect_expression_names(subject, names);
            collect_expression_names(target, names);
        }
        ExpressionKind::SpecLiteral(literal) => match &literal.form {
            SpecLiteralForm::Is(ty) => collect_type_expression_names(ty, names),
            SpecLiteralForm::Spec { target, .. } => collect_expression_names(target, names),
        },
        ExpressionKind::Satisfies { subject, spec } => {
            collect_expression_names(subject, names);
            collect_expression_names(spec, names);
        }
        ExpressionKind::Mapping { lhs, rhs } => {
            collect_expression_names(lhs, names);
            collect_expression_names(rhs, names);
        }
    }
}

fn collect_type_expression_names(ty: &TypeExpression, names: &mut BTreeSet<String>) {
    match ty {
        TypeExpression::Builtin { .. } => {}
        TypeExpression::Parameter { name, .. } => {
            names.insert(name.clone());
        }
        TypeExpression::Command(command) => collect_command_expression_names(command, names),
        TypeExpression::RefinedCommand(command) => {
            collect_refined_command_expression_names(command, names);
        }
        TypeExpression::Tuple(tuple) => {
            for spec in &tuple.elements {
                collect_function_type_spec_names(spec, names);
            }
        }
        TypeExpression::Set(set) => match &set.element {
            SetTypeElement::Spec(spec) => collect_function_type_spec_names(spec, names),
            SetTypeElement::Tuple(tuple) => {
                for spec in &tuple.elements {
                    collect_function_type_spec_names(spec, names);
                }
            }
        },
        TypeExpression::Function(function_type) => {
            for spec in function_type
                .inputs
                .iter()
                .chain(std::iter::once(&function_type.output))
            {
                collect_function_type_spec_names(spec, names);
            }
        }
    }
}

fn collect_function_type_spec_names(spec: &FunctionTypeSpec, names: &mut BTreeSet<String>) {
    if spec.subject != "_" {
        names.insert(spec.subject.clone());
    }
    match &spec.kind {
        FunctionTypeSpecKind::Is(ty) => collect_type_expression_names(ty, names),
        FunctionTypeSpecKind::Spec { target, .. } => collect_expression_names(target, names),
    }
}

fn collect_set_expression_names(set: &SetExpression, names: &mut BTreeSet<String>) {
    collect_set_target_names(&set.target, names);
    for spec in &set.specs {
        collect_expression_names(spec, names);
    }
    if let Some(predicate) = &set.predicate {
        collect_set_predicate_names(predicate, names);
    }
}

fn collect_set_predicate_names(predicate: &SetPredicate, names: &mut BTreeSet<String>) {
    match predicate {
        SetPredicate::Expression(expression) => collect_expression_names(expression, names),
        SetPredicate::Definition { target, value, .. } => {
            collect_set_target_names(target, names);
            collect_expression_names(value, names);
        }
    }
}

fn collect_set_target_names(target: &SetTarget, names: &mut BTreeSet<String>) {
    match &target.kind {
        SetTargetKind::Name(name) => {
            names.insert(name.clone());
        }
        SetTargetKind::PlaceholderForm(form) => collect_placeholder_form_names(form, names),
        SetTargetKind::Expression { expression, .. } => collect_expression_names(expression, names),
        SetTargetKind::Alias { name, target } | SetTargetKind::Introduction { name, target } => {
            names.insert(name.clone());
            collect_set_target_names(target, names);
        }
        SetTargetKind::Function { name, arguments } => {
            names.insert(name.clone());
            for argument in arguments {
                collect_set_target_names(argument, names);
            }
        }
        SetTargetKind::Tuple(elements) => {
            for element in elements {
                if let SetTargetElement::Target(target) = element {
                    collect_set_target_names(target, names);
                }
            }
        }
    }
}

fn collect_command_expression_names(command: &CommandExpression, names: &mut BTreeSet<String>) {
    for expression in command_expression_arguments(command) {
        collect_expression_names(expression, names);
    }
    if let Some(context) = &command.context {
        for argument in &context.arguments {
            match argument {
                CommandContextArgument::Assignment { value, .. } => {
                    collect_expression_names(value, names);
                }
                CommandContextArgument::Declaration(statement) => {
                    collect_declaration_statement_names(statement, names);
                }
                CommandContextArgument::Expression(expression) => {
                    collect_expression_names(expression, names);
                }
                CommandContextArgument::Text(_) => {}
            }
        }
    }
}

fn collect_infix_command_names(command: &InfixCommand, names: &mut BTreeSet<String>) {
    for expression in infix_command_arguments(command) {
        collect_expression_names(expression, names);
    }
}

fn collect_infix_spec_names(spec: &InfixSpec, names: &mut BTreeSet<String>) {
    for expression in infix_spec_arguments(spec) {
        collect_expression_names(expression, names);
    }
}

fn collect_refined_command_expression_names(
    command: &RefinedCommandExpression,
    names: &mut BTreeSet<String>,
) {
    for expression in refined_command_expression_arguments(command) {
        collect_expression_names(expression, names);
    }
}

fn collect_subset_call_names(subset: &SubsetCall, names: &mut BTreeSet<String>) {
    match subset {
        SubsetCall::One { target, first, .. } => {
            names.insert(target.clone());
            names.insert(first.clone());
        }
        SubsetCall::Two {
            target,
            first,
            second,
            ..
        } => {
            names.insert(target.clone());
            names.insert(first.clone());
            names.insert(second.clone());
        }
        SubsetCall::Nested {
            target,
            outer,
            inner_target,
            ..
        } => {
            names.insert(target.clone());
            names.insert(outer.clone());
            names.insert(inner_target.clone());
        }
    }
}

fn validate_when_clause(
    clause: &Clause,
    parameters: &WhenParameters,
    covered_parameters: &mut HashSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    match clause {
        Clause::Declaration(statement) => validate_when_declaration(
            statement,
            parameters,
            covered_parameters,
            path,
            locator,
            event_log,
        ),
        Clause::Expression(expression) => validate_when_expression(
            expression,
            parameters,
            covered_parameters,
            path,
            locator,
            event_log,
        ),
        _ => emit_invalid_when_clause_error(path, locator, event_log),
    }
}

fn validate_when_declaration(
    statement: &DeclarationStatement,
    parameters: &WhenParameters,
    covered_parameters: &mut HashSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    if statement.expansion.is_some() || statement.definition.is_some() {
        emit_invalid_when_clause_error(path, locator, event_log);
        return;
    }

    match &statement.relation {
        Some(DeclarationRelation::Is(_))
        | Some(DeclarationRelation::Spec { .. })
        | Some(DeclarationRelation::InfixSpec { .. }) => {
            for subject in declaration_when_subject_names(statement) {
                validate_when_subject(
                    &subject,
                    parameters,
                    covered_parameters,
                    path,
                    locator,
                    event_log,
                );
            }
        }
        None => emit_invalid_when_clause_error(path, locator, event_log),
    }
}

fn declaration_when_subject_names(statement: &DeclarationStatement) -> Vec<String> {
    match &statement.subject.kind {
        IsSubjectKind::Forms(forms) => forms
            .iter()
            .map(|form| match form {
                IsSubjectForm::Form(form) => {
                    primary_form_name(form).unwrap_or_else(|| key_for_form_or_declaration(form))
                }
                IsSubjectForm::PlaceholderForm(form) => key_for_placeholder_form(form),
                IsSubjectForm::Variadic(variadic) => variadic.name.clone(),
            })
            .collect(),
        IsSubjectKind::Operator(operator) => vec![operator.text.clone()],
    }
}

fn validate_when_expression(
    expression: &Expression,
    parameters: &WhenParameters,
    covered_parameters: &mut HashSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    match &expression.kind {
        ExpressionKind::IsType { subject, .. } => validate_when_expression_subject(
            subject,
            parameters,
            covered_parameters,
            path,
            locator,
            event_log,
        ),
        ExpressionKind::SpecStatement(statement) => validate_when_expression_subject(
            &statement.subject,
            parameters,
            covered_parameters,
            path,
            locator,
            event_log,
        ),
        ExpressionKind::InfixSpecStatement { left, spec, .. } if !spec.predicate => {
            validate_when_subject(
                &key_for_expression(left),
                parameters,
                covered_parameters,
                path,
                locator,
                event_log,
            );
        }
        ExpressionKind::FreshFor { .. } => {}
        _ => emit_invalid_when_clause_error(path, locator, event_log),
    }
}

fn validate_when_expression_subject(
    subject: &Expression,
    parameters: &WhenParameters,
    covered_parameters: &mut HashSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let subject = direct_variadic_slice(subject)
        .map(|slice| slice.name.clone())
        .or_else(|| match &subject.kind {
            ExpressionKind::SubsetCall(SubsetCall::One { target, .. })
            | ExpressionKind::SubsetCall(SubsetCall::Two { target, .. }) => Some(target.clone()),
            ExpressionKind::IndexedCall(call) => Some(call.target.clone()),
            _ => None,
        })
        .unwrap_or_else(|| key_for_expression(subject));
    validate_when_subject(
        &subject,
        parameters,
        covered_parameters,
        path,
        locator,
        event_log,
    );
}

fn validate_when_subject(
    subject: &str,
    parameters: &WhenParameters,
    covered_parameters: &mut HashSet<String>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    if parameters.allowed.contains(subject) {
        covered_parameters.insert(subject.to_string());
        return;
    }

    if parameters.described.as_deref() == Some(subject) {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(subject),
            format!(
                "`when:` requirement for `{subject}` is not allowed because `{subject}` is what this definition describes; state its type on the definition's target instead"
            ),
        );
        return;
    }

    emit_error(
        event_log,
        path,
        locator.locate_symbol(subject),
        format!(
            "`when:` requirement for `{subject}` is not allowed because `{subject}` is not a parameter of this definition"
        ),
    );
}

fn emit_invalid_when_clause_error(
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    emit_error(
        event_log,
        path,
        locator.locate_symbol("when"),
        "`when:` clauses only support `<subject> is <type>` or `<subject> \"op\" <target>` requirements",
    );
}

fn check_optional_clauses<T>(
    section: &Option<T>,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) where
    T: ClauseSection,
{
    if let Some(section) = section {
        for clause in section.clauses() {
            check_clause(clause, context, path, locator, registry, event_log);
        }
    }
}

/// Statement-position clauses (`if:`, `then:`, `iff:`, `where:`, `such_that:`, and
/// the logical combinators) may only contain statements, not specifications. A
/// specification (`x is \real`, `A \:subset:/ B`) introduces symbols and is only
/// valid in a binding position (`exists:`, `given:`, `forAll:`, `let:`); here
/// the predicate form (`is?`, `\:...?:/`) must be used instead. (Binding
/// arguments never reach this path — they are checked directly, not as clauses.)
fn reject_specification_clause(
    clause: &Clause,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    const IS_MESSAGE: &str = "An `is` specification introduces a symbol and is only allowed in `exists:`, `given:`, `forAll:`, or `let:`; use the statement form `is?` here";
    const INFIX_MESSAGE: &str = "An infix specification (`\\:...:/`) introduces a symbol and is only allowed in `exists:`, `given:`, `forAll:`, or `let:`; use the predicate form (`\\:...?:/`) here";

    let (message, subject) = match clause {
        // The logical combinators are position-transparent: their operands inherit
        // the enclosing statement position, so recurse into them.
        Clause::Not(group) => {
            reject_specification_clause(&group.not.argument, path, locator, event_log);
            return;
        }
        Clause::AllOf(group) => {
            reject_specification_clauses(&group.all_of.arguments, path, locator, event_log);
            return;
        }
        Clause::AnyOf(group) => {
            reject_specification_clauses(&group.any_of.arguments, path, locator, event_log);
            return;
        }
        Clause::OneOf(group) => {
            reject_specification_clauses(&group.one_of.arguments, path, locator, event_log);
            return;
        }
        Clause::Equivalently(group) => {
            reject_specification_clauses(&group.equivalently.arguments, path, locator, event_log);
            return;
        }
        Clause::Declaration(statement) => {
            let message = match &statement.relation {
                Some(DeclarationRelation::Is(_)) => IS_MESSAGE,
                Some(DeclarationRelation::InfixSpec { spec, .. }) if !spec.predicate => {
                    INFIX_MESSAGE
                }
                _ => return,
            };
            (message, primary_subject_key(&statement.subject))
        }
        Clause::Expression(expression) => match &expression.kind {
            ExpressionKind::IsType { subject, .. } => (IS_MESSAGE, key_for_expression(subject)),
            ExpressionKind::InfixSpecStatement { left, spec, .. } if !spec.predicate => {
                (INFIX_MESSAGE, key_for_expression(left))
            }
            _ => return,
        },
        // Structured clauses (if/iff/forAll/let/exists/given/piecewise) carry their own
        // binding and statement sub-sections, checked separately — stop here.
        _ => return,
    };

    emit_error(
        event_log,
        path,
        locator.locate_symbol(&subject),
        message.to_owned(),
    );
}

/// Applies [`reject_specification_clause`] to each clause in a statement-position
/// clause list.
fn reject_specification_clauses(
    clauses: &[Clause],
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    for clause in clauses {
        reject_specification_clause(clause, path, locator, event_log);
    }
}

fn assume_clause(
    clause: &Clause,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match clause {
        Clause::Declaration(statement) => {
            if statement.definition.is_some() {
                check_declaration_symbol_self_reference(statement, context, path, locator, event_log);
                let binding_symbols = if let Some(expansion) = &statement.expansion {
                    collect_is_subject_target_symbols_list_only(expansion)
                } else {
                    collect_is_subject_target_symbols_list_only(&statement.subject)
                };
                for symbol in binding_symbols {
                    context.introduce_symbol(&symbol, path, locator, event_log);
                }
            }
            assume_declaration_statement(statement, context, path, locator, registry, event_log);
        }
        Clause::Expression(expression)
            if fact_from_expression_in_context(expression, context).is_some() =>
        {
            assume_fact_expression(expression, context, path, locator, registry, event_log);
            if let Some(fact) = fact_from_expression_in_context(expression, context) {
                context.add_fact(fact);
            }
        }
        Clause::Expression(Expression {
            kind: ExpressionKind::BuiltinCommand(command),
            ..
        }) => {
            assume_builtin_command_expression(command, context, path, locator, registry, event_log);
        }
        Clause::AllOf(group) => {
            for clause in &group.all_of.arguments {
                assume_clause(clause, context, path, locator, registry, event_log);
            }
        }
        Clause::Equivalently(group) => {
            for clause in &group.equivalently.arguments {
                assume_clause(clause, context, path, locator, registry, event_log);
            }
        }
        _ => {
            check_clause(clause, context, path, locator, registry, event_log);
            collect_clause_assumptions(clause, context);
        }
    }
}

fn check_clause(
    clause: &Clause,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if let Some(heading) = clause_heading(clause)
        && let Some(group) = context.justification(&heading.parts.join(".")).cloned()
    {
        check_have_group(&group, context, path, locator, registry, event_log);
        return;
    }
    match clause {
        Clause::Not(group) => check_clause(
            &group.not.argument,
            context,
            path,
            locator,
            registry,
            event_log,
        ),
        Clause::AllOf(group) => {
            for clause in &group.all_of.arguments {
                check_clause(clause, context, path, locator, registry, event_log);
            }
        }
        Clause::Equivalently(group) => {
            for clause in &group.equivalently.arguments {
                check_clause(clause, context, path, locator, registry, event_log);
            }
        }
        Clause::AnyOf(group) => {
            for clause in &group.any_of.arguments {
                check_clause(clause, context, path, locator, registry, event_log);
            }
        }
        Clause::OneOf(group) => {
            for clause in &group.one_of.arguments {
                check_clause(clause, context, path, locator, registry, event_log);
            }
        }
        Clause::Exists(group) => {
            let mut child = context.clone();
            for item in &group.exists.arguments {
                assume_binding_or_spec(item, &mut child, path, locator, registry, event_log);
            }
            if let Some(section) = &group.such_that {
                for clause in &section.arguments {
                    assume_asserted_clause(clause, &mut child, path, locator, registry, event_log);
                }
            }
        }
        Clause::ExistsUnique(group) => {
            let mut child = context.clone();
            for item in &group.exists_unique.arguments {
                assume_binding_or_spec(item, &mut child, path, locator, registry, event_log);
            }
            if let Some(section) = &group.such_that {
                for clause in &section.arguments {
                    assume_asserted_clause(clause, &mut child, path, locator, registry, event_log);
                }
            }
        }
        Clause::ForAll(group) => {
            let mut child = context.clone();
            for item in &group.for_all.arguments {
                assume_binding_or_spec(item, &mut child, path, locator, registry, event_log);
            }
            if let Some(where_) = &group.where_ {
                for clause in &where_.arguments {
                    assume_asserted_clause(clause, &mut child, path, locator, registry, event_log);
                }
            }
            reject_specification_clauses(&group.then.arguments, path, locator, event_log);
            for clause in &group.then.arguments {
                check_clause(clause, &child, path, locator, registry, event_log);
            }
        }
        Clause::Let(group) => {
            let mut child = context.clone();
            for item in &group.let_.arguments {
                assume_binding_or_spec(item, &mut child, path, locator, registry, event_log);
            }
            if let Some(where_) = &group.where_ {
                for clause in &where_.arguments {
                    assume_clause(clause, &mut child, path, locator, registry, event_log);
                }
            }
            reject_specification_clauses(&group.then.arguments, path, locator, event_log);
            for clause in &group.then.arguments {
                check_clause(clause, &child, path, locator, registry, event_log);
            }
        }
        Clause::If(group) => {
            let mut child = context.clone();
            reject_specification_clauses(&group.if_.arguments, path, locator, event_log);
            for clause in &group.if_.arguments {
                assume_clause(clause, &mut child, path, locator, registry, event_log);
            }
            reject_specification_clauses(&group.then.arguments, path, locator, event_log);
            for clause in &group.then.arguments {
                check_clause(clause, &child, path, locator, registry, event_log);
            }
        }
        Clause::Iff(group) => {
            let mut child = context.clone();
            reject_specification_clauses(&group.iff.arguments, path, locator, event_log);
            for clause in &group.iff.arguments {
                assume_clause(clause, &mut child, path, locator, registry, event_log);
            }
            reject_specification_clauses(&group.then.arguments, path, locator, event_log);
            for clause in &group.then.arguments {
                check_clause(clause, &child, path, locator, registry, event_log);
            }
        }
        Clause::Piecewise(group) => {
            let mut child = context.clone();
            reject_specification_clauses(&group.if_.arguments, path, locator, event_log);
            for clause in &group.if_.arguments {
                assume_clause(clause, &mut child, path, locator, registry, event_log);
            }
            reject_specification_clauses(&group.then.arguments, path, locator, event_log);
            for clause in &group.then.arguments {
                check_clause(clause, &child, path, locator, registry, event_log);
            }
            for branch in &group.else_if {
                let mut child = context.clone();
                reject_specification_clauses(&branch.else_if.arguments, path, locator, event_log);
                for clause in &branch.else_if.arguments {
                    assume_clause(clause, &mut child, path, locator, registry, event_log);
                }
                reject_specification_clauses(&branch.then.arguments, path, locator, event_log);
                for clause in &branch.then.arguments {
                    check_clause(clause, &child, path, locator, registry, event_log);
                }
            }
            if let Some(else_) = &group.else_ {
                reject_specification_clauses(&else_.arguments, path, locator, event_log);
                for clause in &else_.arguments {
                    check_clause(clause, context, path, locator, registry, event_log);
                }
            }
        }
        Clause::Have(group) => {
            check_have_group(group, context, path, locator, registry, event_log);
        }
        Clause::Declaration(statement) => {
            check_declaration_statement(statement, context, path, locator, registry, event_log);
        }
        Clause::Expression(expression) => {
            check_expression(expression, context, path, locator, registry, event_log)
        }
    }
}

fn check_builtin_command_expression(
    command: &BuiltinCommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match format_chain(&command.chain).as_str() {
        "map" => check_variadic_map_builtin(command, context, path, locator, registry, event_log),
        "leftReduce" | "rightReduce" => {
            check_variadic_reduce_builtin(command, context, path, locator, registry, event_log)
        }
        "symbol" => check_symbol_for_builtin(command, context, path, locator, event_log),
        "value" => check_value_for_builtin(command, context, path, locator, registry, event_log),
        "symbolicForm" => {
            check_symbolic_form_builtin(command, context, path, locator, registry, event_log)
        }
        "not" => {
            let clauses = parse_builtin_clause_arguments(
                command,
                &builtin_head_arguments(command),
                path,
                locator,
                event_log,
            );
            if clauses.len() != 1 {
                emit_builtin_command_error(
                    command,
                    path,
                    locator,
                    event_log,
                    "`\\\\not{...}` expects exactly one clause argument",
                );
            }
            for clause in &clauses {
                check_clause(clause, context, path, locator, registry, event_log);
            }
            check_builtin_tail_names(command, &[], path, locator, event_log);
        }
        "and" | "allOf" | "or" | "anyOf" | "oneOf" => {
            check_builtin_clause_list(
                command,
                &builtin_head_arguments(command),
                context,
                path,
                locator,
                registry,
                event_log,
            );
            check_builtin_tail_names(command, &[], path, locator, event_log);
        }
        "exists" | "existsUnique" => {
            let mut child = context.clone();
            assume_builtin_binding_arguments(
                command,
                &builtin_head_arguments(command),
                &mut child,
                path,
                locator,
                registry,
                event_log,
            );
            for clause in &parse_builtin_clause_arguments(
                command,
                &builtin_tail_arguments(command, "suchThat"),
                path,
                locator,
                event_log,
            ) {
                assume_asserted_clause(clause, &mut child, path, locator, registry, event_log);
            }
            check_builtin_tail_names(command, &["suchThat"], path, locator, event_log);
        }
        "forAll" => {
            let mut child = context.clone();
            assume_builtin_binding_arguments(
                command,
                &builtin_head_arguments(command),
                &mut child,
                path,
                locator,
                registry,
                event_log,
            );
            for clause in &parse_builtin_clause_arguments(
                command,
                &builtin_tail_arguments(command, "where"),
                path,
                locator,
                event_log,
            ) {
                assume_asserted_clause(clause, &mut child, path, locator, registry, event_log);
            }
            let then_clauses = parse_builtin_clause_arguments(
                command,
                &builtin_tail_arguments(command, "then"),
                path,
                locator,
                event_log,
            );
            if then_clauses.is_empty() {
                emit_builtin_command_error(
                    command,
                    path,
                    locator,
                    event_log,
                    "`\\\\forAll{...}` requires a `:then{...}` tail",
                );
            }
            for clause in &then_clauses {
                check_clause(clause, &child, path, locator, registry, event_log);
            }
            check_builtin_tail_names(command, &["where", "then"], path, locator, event_log);
        }
        "if" => {
            let mut child = context.clone();
            for clause in &parse_builtin_clause_arguments(
                command,
                &builtin_head_arguments(command),
                path,
                locator,
                event_log,
            ) {
                assume_clause(clause, &mut child, path, locator, registry, event_log);
            }
            let then_clauses = parse_builtin_clause_arguments(
                command,
                &builtin_tail_arguments(command, "then"),
                path,
                locator,
                event_log,
            );
            for clause in &then_clauses {
                check_clause(clause, &child, path, locator, registry, event_log);
            }
            check_builtin_tail_names(command, &["then"], path, locator, event_log);
        }
        "have" => {
            let mut child = context.clone();
            for clause in &parse_builtin_clause_arguments(
                command,
                &builtin_tail_arguments(command, "iff"),
                path,
                locator,
                event_log,
            ) {
                assume_clause(clause, &mut child, path, locator, registry, event_log);
            }
            let have_clauses = parse_builtin_clause_arguments(
                command,
                &builtin_head_arguments(command),
                path,
                locator,
                event_log,
            );
            if builtin_tail_arguments(command, "iff").is_empty() {
                emit_builtin_command_error(
                    command,
                    path,
                    locator,
                    event_log,
                    "`\\\\have{...}` requires an `:iff{...}` tail",
                );
            }
            for clause in &have_clauses {
                check_clause(clause, &child, path, locator, registry, event_log);
            }
            check_builtin_tail_names(command, &["iff"], path, locator, event_log);
        }
        "let" => {
            let mut child = context.clone();
            assume_builtin_binding_arguments(
                command,
                &builtin_head_arguments(command),
                &mut child,
                path,
                locator,
                registry,
                event_log,
            );
            for clause in &parse_builtin_clause_arguments(
                command,
                &builtin_tail_arguments(command, "where"),
                path,
                locator,
                event_log,
            ) {
                assume_clause(clause, &mut child, path, locator, registry, event_log);
            }
            let then_clauses = parse_builtin_clause_arguments(
                command,
                &builtin_tail_arguments(command, "then"),
                path,
                locator,
                event_log,
            );
            if then_clauses.is_empty() {
                emit_builtin_command_error(
                    command,
                    path,
                    locator,
                    event_log,
                    "`\\\\let{...}` requires a `:then{...}` tail",
                );
            }
            for clause in &then_clauses {
                check_clause(clause, &child, path, locator, registry, event_log);
            }
            check_builtin_tail_names(command, &["where", "then"], path, locator, event_log);
        }
        "piecewise" => {
            let mut child = context.clone();
            for clause in &parse_builtin_clause_arguments(
                command,
                &builtin_tail_arguments(command, "if"),
                path,
                locator,
                event_log,
            ) {
                assume_clause(clause, &mut child, path, locator, registry, event_log);
            }
            let then_clauses = parse_builtin_clause_arguments(
                command,
                &builtin_tail_arguments(command, "then"),
                path,
                locator,
                event_log,
            );
            if then_clauses.is_empty() {
                emit_builtin_command_error(
                    command,
                    path,
                    locator,
                    event_log,
                    "`\\\\piecewise{...}` requires a `:then{...}` tail",
                );
            }
            for clause in &then_clauses {
                check_clause(clause, &child, path, locator, registry, event_log);
            }
            for clause in &parse_builtin_clause_arguments(
                command,
                &builtin_tail_arguments(command, "else"),
                path,
                locator,
                event_log,
            ) {
                check_clause(clause, context, path, locator, registry, event_log);
            }
            check_builtin_tail_names(command, &["if", "then", "else"], path, locator, event_log);
        }
        other => emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            format!("Unknown builtin clause command `\\\\{other}`"),
        ),
    }
}

fn check_variadic_map_builtin(
    command: &BuiltinCommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut slices = Vec::new();
    for text in builtin_head_arguments(command)
        .into_iter()
        .filter_map(|argument| match argument {
            BuiltinCommandArgument::Text(text) => Some(text.as_str()),
            _ => None,
        })
    {
        for part in text
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            match crate::frontend::formulation::parse_expression(part) {
                Ok(Expression {
                    kind: ExpressionKind::VariadicSlice(slice),
                    ..
                }) => slices.push(slice),
                _ => emit_builtin_command_error(
                    command,
                    path,
                    locator,
                    event_log,
                    format!("`\\map{{...}}` expects variadic slices, found `{part}`"),
                ),
            }
        }
    }
    if slices.is_empty() {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\map{...}` expects at least one variadic slice",
        );
    }
    if let Some(first) = slices.first()
        && !slices.iter().all(|slice| {
            slice.start == first.start
                && slice.index == first.index
                && slice.end == first.end
                && slice.dimensions == first.dimensions
        })
    {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "all `\\map{...}` slices must use exactly the same start, index, and end",
        );
    }
    for slice in &slices {
        check_name(&slice.name, context, path, locator, event_log);
        if let Some(end) = &slice.end {
            check_name(end, context, path, locator, event_log);
        }
    }

    let to = builtin_tail_arguments(command, "to");
    if to.len() != 1 {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\map{...}` requires exactly one `:to{expression}` argument",
        );
    }
    let mut child = context.clone();
    for index in slices.iter().filter_map(|slice| slice.index.as_ref()) {
        child.declare_name(index.clone());
    }
    for argument in to {
        if let BuiltinCommandArgument::Text(text) = argument {
            match crate::frontend::formulation::parse_expression(text) {
                Ok(expression) => {
                    check_expression(&expression, &child, path, locator, registry, event_log)
                }
                Err(error) => emit_builtin_command_error(
                    command,
                    path,
                    locator,
                    event_log,
                    format!("invalid `\\map` result expression: {error}"),
                ),
            }
        }
    }
    check_builtin_tail_names(command, &["to"], path, locator, event_log);
}

fn check_variadic_reduce_builtin(
    command: &BuiltinCommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    _registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let operators = builtin_head_arguments(command);
    if operators.len() != 1 {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "variadic reductions expect exactly one binary operator",
        );
    }
    if let Some(BuiltinCommandArgument::Text(operator)) = operators.first().copied() {
        let operator = operator
            .trim()
            .strip_prefix('`')
            .and_then(|operator| operator.strip_suffix('`'))
            .unwrap_or(operator.trim());
        check_name(operator, context, path, locator, event_log);
    }
    let on = builtin_tail_arguments(command, "on");
    if on.len() != 1 {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "variadic reductions require exactly one `:on{slice}` argument",
        );
    }
    for argument in on {
        let BuiltinCommandArgument::Text(text) = argument else {
            continue;
        };
        match crate::frontend::formulation::parse_expression(text) {
            Ok(Expression {
                kind: ExpressionKind::VariadicSlice(slice),
                ..
            }) => {
                check_variadic_slice_names(&slice, context, path, locator, event_log);
            }
            _ => emit_builtin_command_error(
                command,
                path,
                locator,
                event_log,
                format!("variadic reductions expect a slice after `:on`, found `{text}`"),
            ),
        }
    }
    check_builtin_tail_names(command, &["on"], path, locator, event_log);
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ValueForArg {
    Name(String),
    SymbolFor(String),
}

fn find_matching_closing_brace(after_open: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (index, ch) in after_open.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn unwrap_symbol_for_key(key: &str) -> Option<&str> {
    let after_prefix = key.strip_prefix("\\\\symbol:for{")?;
    let close = find_matching_closing_brace(after_prefix)?;
    if close + 1 != after_prefix.len() {
        return None;
    }
    let name = after_prefix[..close].trim();
    if name.is_empty() { None } else { Some(name) }
}

fn parse_single_name_from_builtin_arg(argument: &BuiltinCommandArgument) -> Option<String> {
    match argument {
        BuiltinCommandArgument::Expression(expression) => match &expression.kind {
            ExpressionKind::Name(name)
                if !is_decimal_literal(name) && !is_negative_integer_literal(name) =>
            {
                Some(unstropped_name(name))
            }
            _ => None,
        },
        BuiltinCommandArgument::Text(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            let expression = crate::frontend::formulation::parse_expression(trimmed).ok()?;
            match expression.kind {
                ExpressionKind::Name(name)
                    if !is_decimal_literal(&name) && !is_negative_integer_literal(&name) =>
                {
                    Some(unstropped_name(&name))
                }
                _ => None,
            }
        }
        BuiltinCommandArgument::Declaration(_) | BuiltinCommandArgument::LabelRef(_) => None,
    }
}

fn extract_symbol_for_name(command: &BuiltinCommandExpression) -> Option<String> {
    if format_chain(&command.chain) != "symbol"
        || !command.head_args.is_empty()
        || command.tail.len() != 1
    {
        return None;
    }
    let tail = &command.tail[0];
    if format_chain(&tail.chain) != "for"
        || tail.args.len() != 1
        || tail.args[0].arguments.len() != 1
    {
        return None;
    }
    parse_single_name_from_builtin_arg(&tail.args[0].arguments[0])
}

fn extract_value_for_arg(command: &BuiltinCommandExpression) -> Option<ValueForArg> {
    if format_chain(&command.chain) != "value"
        || !command.head_args.is_empty()
        || command.tail.len() != 1
    {
        return None;
    }
    let tail = &command.tail[0];
    if format_chain(&tail.chain) != "for"
        || tail.args.len() != 1
        || tail.args[0].arguments.len() != 1
    {
        return None;
    }
    match &tail.args[0].arguments[0] {
        BuiltinCommandArgument::Expression(expression) => match &expression.kind {
            ExpressionKind::Name(name)
                if !is_decimal_literal(name) && !is_negative_integer_literal(name) =>
            {
                Some(ValueForArg::Name(unstropped_name(name)))
            }
            ExpressionKind::BuiltinCommand(inner) => {
                extract_symbol_for_name(inner).map(ValueForArg::SymbolFor)
            }
            _ => None,
        },
        BuiltinCommandArgument::Text(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            let expression = crate::frontend::formulation::parse_expression(trimmed).ok()?;
            match expression.kind {
                ExpressionKind::Name(name)
                    if !is_decimal_literal(&name) && !is_negative_integer_literal(&name) =>
                {
                    Some(ValueForArg::Name(unstropped_name(&name)))
                }
                ExpressionKind::BuiltinCommand(inner) => {
                    extract_symbol_for_name(&inner).map(ValueForArg::SymbolFor)
                }
                _ => None,
            }
        }
        BuiltinCommandArgument::Declaration(_) | BuiltinCommandArgument::LabelRef(_) => None,
    }
}

#[derive(Clone, Debug)]
enum SymbolicFormArg {
    Expression(Expression),
    Label(Label),
}

fn unwrap_symbolic_form_of_key(key: &str) -> Option<&str> {
    let after_prefix = key.strip_prefix("\\\\symbolicForm:of{")?;
    let close = find_matching_closing_brace(after_prefix)?;
    if close + 1 != after_prefix.len() {
        return None;
    }
    let inner = after_prefix[..close].trim();
    if inner.is_empty() { None } else { Some(inner) }
}

fn extract_symbolic_form_arg(command: &BuiltinCommandExpression) -> Option<SymbolicFormArg> {
    if format_chain(&command.chain) != "symbolicForm"
        || !command.head_args.is_empty()
        || command.tail.len() != 1
    {
        return None;
    }
    let tail = &command.tail[0];
    if format_chain(&tail.chain) != "of"
        || tail.args.len() != 1
        || tail.args[0].arguments.len() != 1
    {
        return None;
    }
    match &tail.args[0].arguments[0] {
        BuiltinCommandArgument::LabelRef(label) => Some(SymbolicFormArg::Label(label.clone())),
        BuiltinCommandArgument::Expression(expression) => {
            Some(SymbolicFormArg::Expression(expression.clone()))
        }
        BuiltinCommandArgument::Text(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return None;
            }
            if trimmed.starts_with("(:") {
                let mut labels = crate::frontend::formulation::parse_label_references(trimmed).ok()?;
                if labels.len() == 1 {
                    return Some(SymbolicFormArg::Label(labels.remove(0)));
                }
                return None;
            }
            crate::frontend::formulation::parse_expression(trimmed)
                .ok()
                .map(SymbolicFormArg::Expression)
        }
        BuiltinCommandArgument::Declaration(_) => None,
    }
}

fn expression_symbolic_form_arg(expression: &Expression) -> Option<SymbolicFormArg> {
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            expression_symbolic_form_arg(expression)
        }
        ExpressionKind::BuiltinCommand(command) => extract_symbolic_form_arg(command),
        _ => None,
    }
}

fn expression_is_symbolic_form_of(expression: &Expression) -> bool {
    expression_symbolic_form_arg(expression).is_some()
}

fn expression_symbol_for_name(expression: &Expression) -> Option<String> {
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            expression_symbol_for_name(expression)
        }
        ExpressionKind::BuiltinCommand(command) => extract_symbol_for_name(command),
        _ => None,
    }
}

fn expression_value_for_arg(expression: &Expression) -> Option<ValueForArg> {
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            expression_value_for_arg(expression)
        }
        ExpressionKind::BuiltinCommand(command) => extract_value_for_arg(command),
        _ => None,
    }
}

fn register_declaration_symbol_binding(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
) {
    let Some(definition) = &statement.definition else {
        return;
    };
    let subject = primary_subject_key(&statement.subject);
    register_symbol_binding_from_expression(&subject, definition, context);
}

fn register_symbol_binding_from_expression(
    subject: &str,
    expression: &Expression,
    context: &mut TypeContext,
) {
    if let Some(target_name) = expression_symbol_for_name(expression) {
        context.add_symbol_target(subject.to_owned(), target_name);
        return;
    }
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            register_symbol_binding_from_expression(subject, expression, context);
        }
        ExpressionKind::Name(name) => {
            if let Some(target) = context.resolve_symbol_target(name) {
                context.add_symbol_target(subject.to_owned(), target);
            }
        }
        _ => {}
    }
}

fn check_declaration_symbol_self_reference(
    statement: &DeclarationStatement,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let Some(definition) = &statement.definition else {
        return;
    };
    if is_single_function_declaration(&statement.subject) {
        return;
    }
    let newly_introduced: HashSet<String> = declaration_target_symbols_list(statement)
        .into_iter()
        .filter(|symbol| !context.has_name(symbol))
        .map(|symbol| unstropped_name(&symbol))
        .collect();
    if newly_introduced.is_empty() {
        return;
    }
    let referenced = expression_symbol_for_name(definition).or_else(|| {
        expression_value_for_arg(definition).map(|arg| match arg {
            ValueForArg::Name(name) | ValueForArg::SymbolFor(name) => name,
        })
    });
    if let Some(name) = referenced
        && newly_introduced.contains(&name)
    {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&name),
            format!("Unrecognized symbol `{name}`"),
        );
    }
    if let Some(SymbolicFormArg::Expression(inner)) = expression_symbolic_form_arg(definition) {
        let mut names = BTreeSet::new();
        collect_expression_names(&inner, &mut names);
        for name in names {
            let unstropped = unstropped_name(&name);
            if newly_introduced.contains(&unstropped) {
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(&unstropped),
                    format!("Unrecognized symbol `{unstropped}`"),
                );
            }
        }
    }
}

fn check_symbol_for_builtin(
    command: &BuiltinCommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    if !command.head_args.is_empty() {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\\\symbol` does not take direct arguments; use `\\\\symbol:for{name}`",
        );
    }
    check_builtin_tail_names(command, &["for"], path, locator, event_log);
    let for_tails: Vec<&BuiltinCommandTailPart> = command
        .tail
        .iter()
        .filter(|tail| format_chain(&tail.chain) == "for")
        .collect();
    if for_tails.is_empty() {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\\\symbol:for{...}` requires a `:for{name}` argument",
        );
        return;
    }
    let for_args = builtin_tail_arguments(command, "for");
    if for_tails.len() != 1 || for_tails[0].args.len() != 1 || for_args.len() != 1 {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\\\symbol:for{...}` accepts only a single name",
        );
        return;
    }
    let Some(name) = parse_single_name_from_builtin_arg(for_args[0]) else {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\\\symbol:for{...}` accepts only a single name",
        );
        return;
    };
    if !context.has_name(&name) {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&name),
            format!("Unrecognized symbol `{name}`"),
        );
    }
}

fn check_value_for_builtin(
    command: &BuiltinCommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if !command.head_args.is_empty() {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\\\value` does not take direct arguments; use `\\\\value:for{name}`",
        );
    }
    check_builtin_tail_names(command, &["for"], path, locator, event_log);
    let for_tails: Vec<&BuiltinCommandTailPart> = command
        .tail
        .iter()
        .filter(|tail| format_chain(&tail.chain) == "for")
        .collect();
    if for_tails.is_empty() {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\\\value:for{...}` requires a `:for{name}` argument",
        );
        return;
    }
    let for_args = builtin_tail_arguments(command, "for");
    if for_tails.len() != 1 || for_tails[0].args.len() != 1 || for_args.len() != 1 {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\\\value:for{...}` accepts only a single name",
        );
        return;
    }
    let Some(arg) = extract_value_for_arg(command) else {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\\\value:for{...}` accepts only a single symbol name or `\\\\symbol:for{name}`",
        );
        return;
    };
    match arg {
        ValueForArg::Name(name) => {
            if !context.has_name(&name) {
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(&name),
                    format!("Unrecognized symbol `{name}`"),
                );
                return;
            }
            let required = TypeFact::Is {
                subject: name.clone(),
                ty: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
                signature: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
            };
            if !prove_fact(&required, context, registry) {
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(&name),
                    format!(
                        "`\\\\value:for{{...}}` expects a `\\\\symbol`, but `{name}` does not have type `\\\\symbol`"
                    ),
                );
            }
        }
        ValueForArg::SymbolFor(inner_name) => {
            if !context.has_name(&inner_name) {
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(&inner_name),
                    format!("Unrecognized symbol `{inner_name}`"),
                );
            }
        }
    }
}

fn expression_is_symbol_typed(
    expression: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    if expression_symbol_for_name(expression).is_some() {
        return true;
    }
    let key = effective_key_for_expression(expression, context, registry);
    let required = TypeFact::Is {
        subject: key.clone(),
        ty: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
        signature: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
    };
    if prove_fact(&required, context, registry) {
        return true;
    }
    let mut resolving = HashSet::new();
    let result_facts = expression_result_facts(expression, &key, context, registry, &mut resolving);
    if result_facts.is_empty() {
        return false;
    }
    let mut extended = context.clone();
    for fact in result_facts {
        extended.add_fact(fact);
    }
    prove_fact(&required, &extended, registry)
}

fn check_symbolic_form_builtin(
    command: &BuiltinCommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if !command.head_args.is_empty() {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\\\symbolicForm` does not take direct arguments; use `\\\\symbolicForm:of{...}`",
        );
        if command.tail.is_empty() {
            return;
        }
    }
    check_builtin_tail_names(command, &["of"], path, locator, event_log);
    let of_tails: Vec<&BuiltinCommandTailPart> = command
        .tail
        .iter()
        .filter(|tail| format_chain(&tail.chain) == "of")
        .collect();
    if of_tails.is_empty() {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\\\symbolicForm:of{...}` requires an `:of{...}` argument",
        );
        return;
    }
    let of_args = builtin_tail_arguments(command, "of");
    if of_tails.len() != 1 || of_tails[0].args.len() != 1 || of_args.len() != 1 {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            "`\\\\symbolicForm:of{...}` accepts only a single expression or `(:label:)` reference",
        );
        return;
    }
    let Some(arg) = extract_symbolic_form_arg(command) else {
        let message = match of_args[0] {
            BuiltinCommandArgument::Text(text) if text.trim().starts_with("(:") => {
                "`\\\\symbolicForm:of{...}` accepts a single label reference of the form `(:label:)`"
            }
            _ => "`\\\\symbolicForm:of{...}` expects a valid expression or `(:label:)` reference",
        };
        emit_builtin_command_error(command, path, locator, event_log, message);
        return;
    };
    match arg {
        SymbolicFormArg::Expression(expression) => {
            check_expression(&expression, context, path, locator, registry, event_log);
        }
        SymbolicFormArg::Label(label) => {
            let key = label.to_string();
            if !context.has_reference_label(&key) {
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(&key),
                    format!("Unknown reference label `{key}`"),
                );
            }
        }
    }
}

fn expression_is_symbolic_form_typed(
    expression: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    if expression_is_symbolic_form_of(expression) {
        return true;
    }
    let key = effective_key_for_expression(expression, context, registry);
    let required = TypeFact::Is {
        subject: key.clone(),
        ty: BUILTIN_SYMBOLIC_FORM_SIGNATURE.to_owned(),
        signature: BUILTIN_SYMBOLIC_FORM_SIGNATURE.to_owned(),
    };
    if prove_fact(&required, context, registry) {
        return true;
    }
    let mut resolving = HashSet::new();
    let result_facts = expression_result_facts(expression, &key, context, registry, &mut resolving);
    if result_facts.is_empty() {
        return false;
    }
    let mut extended = context.clone();
    for fact in result_facts {
        extended.add_fact(fact);
    }
    prove_fact(&required, &extended, registry)
}

fn assume_builtin_command_expression(
    command: &BuiltinCommandExpression,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match format_chain(&command.chain).as_str() {
        "and" | "allOf" => {
            for clause in &parse_builtin_clause_arguments(
                command,
                &builtin_head_arguments(command),
                path,
                locator,
                event_log,
            ) {
                assume_clause(clause, context, path, locator, registry, event_log);
            }
            check_builtin_tail_names(command, &[], path, locator, event_log);
        }
        _ => check_builtin_command_expression(command, context, path, locator, registry, event_log),
    }
}

fn check_builtin_clause_list(
    command: &BuiltinCommandExpression,
    arguments: &[&BuiltinCommandArgument],
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let clauses = parse_builtin_clause_arguments(command, arguments, path, locator, event_log);
    if clauses.is_empty() {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            format!(
                "`\\\\{}{}` expects at least one clause argument",
                format_chain(&command.chain),
                "{...}"
            ),
        );
    }
    for clause in &clauses {
        check_clause(clause, context, path, locator, registry, event_log);
    }
}

fn assume_builtin_binding_arguments(
    command: &BuiltinCommandExpression,
    arguments: &[&BuiltinCommandArgument],
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if arguments.is_empty() {
        emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            format!(
                "`\\\\{}{}` expects at least one binding argument",
                format_chain(&command.chain),
                "{...}"
            ),
        );
    }
    for argument in arguments {
        assume_builtin_binding_argument(
            command, argument, context, path, locator, registry, event_log,
        );
    }
}

fn assume_builtin_binding_argument(
    command: &BuiltinCommandExpression,
    argument: &BuiltinCommandArgument,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match argument {
        BuiltinCommandArgument::Text(argument) => {
            match crate::frontend::formulation::parse_refined_declaration_statement(argument) {
                Ok(statement) => {
                    assume_declaration_statement(
                        &statement, context, path, locator, registry, event_log,
                    );
                }
                Err(declaration_error) => {
                    match crate::frontend::formulation::parse_expression(argument) {
                        Ok(expression) => {
                            assume_fact_expression(
                                &expression,
                                context,
                                path,
                                locator,
                                registry,
                                event_log,
                            );
                            if let Some(fact) =
                                fact_from_expression_in_context(&expression, context)
                            {
                                context.add_fact(fact);
                            }
                        }
                        Err(expression_error) => emit_builtin_command_error(
                            command,
                            path,
                            locator,
                            event_log,
                            format!(
                                "Invalid builtin binding `{argument}`: {declaration_error}; {expression_error}"
                            ),
                        ),
                    }
                }
            }
        }
        BuiltinCommandArgument::Declaration(statement) => {
            assume_declaration_statement(statement, context, path, locator, registry, event_log);
        }
        BuiltinCommandArgument::Expression(expression) => {
            assume_fact_expression(expression, context, path, locator, registry, event_log);
            if let Some(fact) = fact_from_expression_in_context(expression, context) {
                context.add_fact(fact);
            }
        }
        BuiltinCommandArgument::LabelRef(label) => emit_builtin_command_error(
            command,
            path,
            locator,
            event_log,
            format!("Invalid builtin binding `(:{label}:)`"),
        ),
    }
}

fn parse_builtin_clause_arguments(
    command: &BuiltinCommandExpression,
    arguments: &[&BuiltinCommandArgument],
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) -> Vec<Clause> {
    arguments
        .iter()
        .filter_map(|argument| match argument {
            BuiltinCommandArgument::Text(argument) => {
                if let Ok(statement) =
                    crate::frontend::formulation::parse_refined_declaration_statement(argument)
                {
                    return Some(Clause::Declaration(statement));
                }

                match crate::frontend::formulation::parse_expression(argument) {
                    Ok(expression) => Some(Clause::Expression(expression)),
                    Err(error) => {
                        emit_builtin_command_error(
                            command,
                            path,
                            locator,
                            event_log,
                            format!("Invalid builtin clause argument `{argument}`: {error}"),
                        );
                        None
                    }
                }
            }
            BuiltinCommandArgument::Declaration(statement) => {
                Some(Clause::Declaration(statement.clone()))
            }
            BuiltinCommandArgument::Expression(expression) => {
                Some(Clause::Expression(expression.clone()))
            }
            BuiltinCommandArgument::LabelRef(label) => {
                emit_builtin_command_error(
                    command,
                    path,
                    locator,
                    event_log,
                    format!("Invalid builtin clause argument `(:{label}:)`"),
                );
                None
            }
        })
        .collect()
}

fn builtin_head_arguments(command: &BuiltinCommandExpression) -> Vec<&BuiltinCommandArgument> {
    builtin_args_arguments(&command.head_args)
}

fn builtin_tail_arguments<'a>(
    command: &'a BuiltinCommandExpression,
    name: &str,
) -> Vec<&'a BuiltinCommandArgument> {
    command
        .tail
        .iter()
        .filter(|tail| format_chain(&tail.chain) == name)
        .flat_map(|tail| builtin_args_arguments(&tail.args))
        .collect()
}

fn builtin_args_arguments(args: &[BuiltinCommandArgs]) -> Vec<&BuiltinCommandArgument> {
    args.iter().flat_map(|args| args.arguments.iter()).collect()
}

fn check_builtin_tail_names(
    command: &BuiltinCommandExpression,
    allowed: &[&str],
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    for tail in &command.tail {
        let name = format_chain(&tail.chain);
        if !allowed.iter().any(|allowed| allowed == &name) {
            emit_builtin_command_error(
                command,
                path,
                locator,
                event_log,
                format!(
                    "Unexpected tail `:{name}` for builtin command `\\\\{}`",
                    format_chain(&command.chain)
                ),
            );
        }
    }
}

fn emit_builtin_command_error(
    command: &BuiltinCommandExpression,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
    message: impl Into<String>,
) {
    emit_error(
        event_log,
        path,
        locator.locate_symbol(&format_chain(&command.chain)),
        message,
    );
}

fn assume_binding_or_spec(
    item: &BindingOrSpec,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match item {
        BindingOrSpec::Declaration(statement) => {
            introduce_declaration_statement_symbols(statement, context, path, locator, event_log);
            assume_declaration_statement(statement, context, path, locator, registry, event_log);
        }
    }
}

fn collect_clause_assumptions(clause: &Clause, context: &mut TypeContext) {
    match clause {
        Clause::Declaration(statement) => {
            declare_is_subject(&statement.subject, context);
            if let Some(expansion) = &statement.expansion {
                declare_is_subject(expansion, context);
            }
            register_declaration_symbol_binding(statement, context);
            for fact in facts_from_declaration_statement_in_context(statement, context) {
                context.add_fact(fact);
            }
            if let Some((left, right)) = declaration_substitution(statement) {
                let right = context.reduce_value_for_in_key(&right);
                context.add_substitution(left, right);
            }
        }
        Clause::Expression(expression) => {
            if let Some(fact) = fact_from_expression_in_context(expression, context) {
                context.add_fact(fact);
            }
        }
        Clause::AllOf(group) => {
            for clause in &group.all_of.arguments {
                collect_clause_assumptions(clause, context);
            }
        }
        Clause::Equivalently(group) => {
            for clause in &group.equivalently.arguments {
                collect_clause_assumptions(clause, context);
            }
        }
        Clause::Have(group) => {
            for clause in &group.have.arguments {
                collect_clause_assumptions(clause, context);
            }
        }
        _ => {}
    }
}

/// Checks a declaration's `:=` value. A function-literal value whose declaration
/// has an `is <type>` relation is checked with that type available, so a bare
/// parameter's spec can be inferred from it.
fn check_declaration_definition(
    statement: &DeclarationStatement,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(definition) = &statement.definition else {
        return;
    };
    if is_variadic_subject(&statement.subject) {
        check_variadic_operand(definition, context, path, locator, registry, event_log);
        return;
    }
    if matches!(definition.kind, ExpressionKind::Mapping { .. }) {
        let expected = match &statement.relation {
            Some(DeclarationRelation::Is(ty)) => Some(ty),
            _ => None,
        };
        let expected_subject = primary_subject_key(&statement.subject);
        check_mapping_expression(
            definition,
            expected,
            Some(&expected_subject),
            context,
            path,
            locator,
            registry,
            event_log,
        );
    } else {
        check_expression(definition, context, path, locator, registry, event_log);
    }
}

fn check_declaration_statement(
    statement: &DeclarationStatement,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    record_declaration_line_types(statement, context, registry);
    if establish_labeled_declaration_statement(
        statement, context, path, locator, registry, event_log,
    ) {
        return;
    }
    check_is_subject(&statement.subject, context, path, locator, event_log);
    if let Some(expansion) = &statement.expansion {
        check_is_subject(expansion, context, path, locator, event_log);
    }
    check_declaration_definition(statement, context, path, locator, registry, event_log);
    if let Some(relation) = &statement.relation {
        check_declaration_relation(relation, context, path, locator, registry, event_log);
    }
    check_declaration_spec_facts_supported(statement, context, path, locator, registry, event_log);
}

/// Assumes one endpoint of a `Relation:` (`between:`/`and:` or `from:`/`to:`).
///
/// A declared subject introduces its symbol and facts into scope; a `#topic`
/// reference names an external documentation topic and introduces nothing.
fn assume_relation_subject(
    subject: &RelationSubject,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if let RelationSubject::Declaration(statement) = subject {
        introduce_declaration_statement_symbols(statement, context, path, locator, event_log);
        assume_declaration_statement(statement, context, path, locator, registry, event_log);
    }
}

/// Introduces the inferred parameters (`X?`) that appear in a declaration
/// statement into scope, taking each one's type from the command definition its
/// argument position belongs to. Runs in the assume phase, before the relation is
/// checked, so the injected facts satisfy the subsequent requirement check and are
/// visible to every later use of the symbol.
fn declare_inferred_parameters(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if let Some(relation) = &statement.relation {
        match relation {
            DeclarationRelation::Is(ty) => {
                declare_inferred_parameters_in_type_expression(
                    ty, context, path, locator, registry, event_log,
                );
            }
            DeclarationRelation::Spec { target, .. } => {
                if let ExpressionKind::InferredName(name) = &target.kind {
                    declare_bare_inferred_name(name, context, path, locator, event_log);
                } else {
                    declare_inferred_parameters_in_expression(
                        target, context, path, locator, registry, event_log,
                    );
                }
            }
            DeclarationRelation::InfixSpec { spec, target } => {
                let active_spec = active_infix_spec(spec, context);
                let shape = shape_for_infix_spec(&active_spec);
                let mut arguments: Vec<&Expression> = Vec::new();
                // Positional slot 0 is the subject of the infix spec; pass a
                // placeholder expression if we only need to inject inferred
                // parameters in `spec` args and `target`.
                let spec_args = infix_spec_arguments(&active_spec);
                arguments.extend(spec_args.iter().copied());
                arguments.push(target);
                inject_infix_spec_inferred_parameters(
                    &shape.signature,
                    &primary_subject_key(&statement.subject),
                    &arguments,
                    context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
                for arg in spec_args {
                    declare_inferred_parameters_in_expression(
                        arg, context, path, locator, registry, event_log,
                    );
                }
                declare_inferred_parameters_in_expression(
                    target, context, path, locator, registry, event_log,
                );
            }
        }
    }
    if let Some(definition) = &statement.definition {
        declare_inferred_parameters_in_expression(
            definition, context, path, locator, registry, event_log,
        );
    }
}

fn declare_inferred_parameters_in_type_expression(
    ty: &TypeExpression,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match ty {
        TypeExpression::Command(command) => {
            let active = active_command_expression(command, context);
            let shape = shape_for_command_expression(&active);
            let arguments = command_expression_arguments(&active);
            let signature = resolved_command_signature(&shape, registry);
            inject_inferred_parameters(
                &signature, &arguments, context, path, locator, registry, event_log,
            );
            for argument in arguments {
                declare_inferred_parameters_in_expression(
                    argument, context, path, locator, registry, event_log,
                );
            }
        }
        TypeExpression::RefinedCommand(command) => {
            let active = active_refined_command_expression(command, context);
            let shape = shape_for_refined_command_expression(&active);
            let arguments = refined_command_expression_arguments(&active);
            if registry.type_infos.contains_key(&shape.signature) {
                inject_inferred_parameters(
                    &shape.signature,
                    &arguments,
                    context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
            } else {
                let base_shape = shape_for_refined_command_base(&active);
                let base_arguments = refined_command_base_arguments(&active);
                inject_inferred_parameters(
                    &base_shape.signature,
                    &base_arguments,
                    context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
                for part in &active.parts {
                    let part_shape = shape_for_refined_command_part(&active, part);
                    let part_own_arguments = refined_command_part_own_arguments(part);
                    if registry.type_infos.contains_key(&part_shape.signature) {
                        let mut full_part_args = part_own_arguments;
                        full_part_args.extend(base_arguments.iter().copied());
                        inject_inferred_parameters(
                            &part_shape.signature,
                            &full_part_args,
                            context,
                            path,
                            locator,
                            registry,
                            event_log,
                        );
                    } else if let Some(prefix) = refined_signature_prefix(&part_shape.signature)
                        && let Some((_, anc_def)) = resolve_inherited_refinement_definition(
                            &base_shape.signature,
                            &prefix,
                            registry,
                        )
                    {
                        inject_inferred_parameters(
                            &anc_def.shape.signature,
                            &part_own_arguments,
                            context,
                            path,
                            locator,
                            registry,
                            event_log,
                        );
                    }
                }
            }
            for argument in arguments {
                declare_inferred_parameters_in_expression(
                    argument, context, path, locator, registry, event_log,
                );
            }
        }
        TypeExpression::Tuple(tuple) => {
            for spec in &tuple.elements {
                declare_inferred_parameters_in_function_type_spec(
                    spec, context, path, locator, registry, event_log,
                );
            }
        }
        TypeExpression::Set(set) => match &set.element {
            SetTypeElement::Spec(spec) => declare_inferred_parameters_in_function_type_spec(
                spec, context, path, locator, registry, event_log,
            ),
            SetTypeElement::Tuple(tuple) => {
                for spec in &tuple.elements {
                    declare_inferred_parameters_in_function_type_spec(
                        spec, context, path, locator, registry, event_log,
                    );
                }
            }
        },
        TypeExpression::Function(function) => {
            for spec in function
                .inputs
                .iter()
                .chain(std::iter::once(&function.output))
            {
                if let FunctionTypeSpecKind::Is(ty) = &spec.kind {
                    declare_inferred_parameters_in_type_expression(
                        ty, context, path, locator, registry, event_log,
                    );
                }
            }
        }
        TypeExpression::Builtin { .. } | TypeExpression::Parameter { .. } => {}
    }
}

fn declare_inferred_parameters_in_function_type_spec(
    spec: &FunctionTypeSpec,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match &spec.kind {
        FunctionTypeSpecKind::Is(ty) => declare_inferred_parameters_in_type_expression(
            ty, context, path, locator, registry, event_log,
        ),
        FunctionTypeSpecKind::Spec { target, .. } => declare_inferred_parameters_in_expression(
            target, context, path, locator, registry, event_log,
        ),
    }
}

/// Recursively finds command expressions carrying inferred parameters inside a
/// general expression (a `Spec:`/`InfixSpec:` target or a definition body).
fn declare_inferred_parameters_in_expression(
    expression: &Expression,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match &expression.kind {
        ExpressionKind::Command(command) => {
            let active = active_command_expression(command, context);
            let shape = shape_for_command_expression(&active);
            let arguments = command_expression_arguments(&active);
            let signature = resolved_command_signature(&shape, registry);
            inject_inferred_parameters(
                &signature, &arguments, context, path, locator, registry, event_log,
            );
            for argument in arguments {
                declare_inferred_parameters_in_expression(
                    argument, context, path, locator, registry, event_log,
                );
            }
        }
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            declare_inferred_parameters_in_expression(
                expression, context, path, locator, registry, event_log,
            );
        }
        ExpressionKind::Coercion {
            value: expression,
            ty,
            ..
        } => {
            declare_inferred_parameters_in_expression(
                expression, context, path, locator, registry, event_log,
            );
            declare_inferred_parameters_in_type_expression(
                ty, context, path, locator, registry, event_log,
            );
        }
        ExpressionKind::IsType { subject, ty } => {
            declare_inferred_parameters_in_expression(
                subject, context, path, locator, registry, event_log,
            );
            declare_inferred_parameters_in_type_expression(
                ty, context, path, locator, registry, event_log,
            );
        }
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => {
            declare_inferred_parameters_in_expression(
                subject, context, path, locator, registry, event_log,
            );
            declare_inferred_parameters_in_expression(
                collection, context, path, locator, registry, event_log,
            );
        }
        ExpressionKind::FreshFor { symbol, target } => {
            declare_inferred_parameters_in_expression(
                symbol, context, path, locator, registry, event_log,
            );
            declare_inferred_parameters_in_expression(
                target, context, path, locator, registry, event_log,
            );
        }
        _ => {}
    }
}

fn declare_bare_inferred_name(
    name: &str,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    if context.has_name(name) {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(name),
            format!("Inferred parameter `{name}` is already introduced"),
        );
        return;
    }
    context.declare_name(name.to_owned());
    context.declare_defined_symbol(name.to_owned());
}

/// Declares inferred parameters (`X?`) appearing in the tail arguments or
/// right-hand target of a spec-infix declaration (`A \:subset:/ U?`) and injects
/// the corresponding typing requirements from the infix spec's definition.
fn inject_infix_spec_inferred_parameters(
    signature: &str,
    subject_key: &str,
    trailing_arguments: &[&Expression],
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if !trailing_arguments
        .iter()
        .any(|argument| matches!(argument.kind, ExpressionKind::InferredName(_)))
    {
        return;
    }
    let Some(info) = registry.type_infos.get(signature) else {
        for argument in trailing_arguments {
            if let ExpressionKind::InferredName(name) = &argument.kind {
                declare_bare_inferred_name(name, context, path, locator, event_log);
            }
        }
        return;
    };

    let mut actuals = Vec::with_capacity(trailing_arguments.len() + 1);
    actuals.push(context.normalize_key(subject_key));
    for argument in trailing_arguments {
        actuals.push(context.normalize_key(&effective_key_for_expression(
            argument, context, registry,
        )));
    }
    let substitutions = info
        .parameters
        .iter()
        .zip(&actuals)
        .map(|(name, actual)| (name.clone(), actual.clone()))
        .collect::<HashMap<_, _>>();

    let mut introduced_parameters = Vec::new();
    for (offset, argument) in trailing_arguments.iter().enumerate() {
        let ExpressionKind::InferredName(name) = &argument.kind else {
            continue;
        };
        if context.has_name(name) {
            emit_error(
                event_log,
                path,
                locator.locate_symbol(name),
                format!("Inferred parameter `{name}` is already introduced"),
            );
            continue;
        }
        context.declare_name(name.clone());
        context.declare_defined_symbol(name.clone());
        if let Some(parameter) = info.parameters.get(offset + 1) {
            introduced_parameters.push(parameter.clone());
        }
    }

    for requirement in &info.requirements {
        if info
            .hidden_parameters
            .iter()
            .any(|name| fact_mentions_name(requirement, name))
            || info
                .using_parameters
                .iter()
                .any(|name| fact_mentions_name(requirement, name))
        {
            continue;
        }
        if introduced_parameters
            .iter()
            .any(|parameter| parameter == fact_subject(requirement))
        {
            context.add_fact(substitute_fact(requirement, &substitutions));
        }
    }
}

/// Given a command's resolved `signature` and its ordered argument expressions,
/// declares every argument written as an inferred parameter (`X?`) and injects
/// the definition requirement(s) that type it. Argument i corresponds to
/// `info.parameters[i]` (the same positional correspondence the requirement check
/// relies on).
fn inject_inferred_parameters(
    signature: &str,
    arguments: &[&Expression],
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if !arguments
        .iter()
        .any(|argument| matches!(argument.kind, ExpressionKind::InferredName(_)))
    {
        return;
    }
    let Some(info) = registry.type_infos.get(signature) else {
        return;
    };

    let actuals = arguments
        .iter()
        .map(|argument| effective_key_for_expression(argument, context, registry))
        .collect::<Vec<_>>();
    let substitutions = info
        .parameters
        .iter()
        .zip(&actuals)
        .map(|(name, actual)| (name.clone(), context.normalize_key(actual)))
        .collect::<HashMap<_, _>>();

    // Declare each inferred name first, so a requirement on one inferred parameter
    // that references another resolves once all are in scope.
    let mut introduced_parameters = Vec::new();
    for (index, argument) in arguments.iter().enumerate() {
        let ExpressionKind::InferredName(name) = &argument.kind else {
            continue;
        };
        let Some(parameter) = info.parameters.get(index) else {
            continue;
        };
        if context.has_name(name) {
            emit_error(
                event_log,
                path,
                locator.locate_symbol(name),
                format!("Inferred parameter `{name}` is already introduced"),
            );
            continue;
        }
        context.declare_name(name.clone());
        context.declare_defined_symbol(name.clone());
        introduced_parameters.push(parameter.clone());
    }

    // Inject the requirement(s) that type each introduced inferred parameter.
    for requirement in &info.requirements {
        if info
            .hidden_parameters
            .iter()
            .any(|name| fact_mentions_name(requirement, name))
            || info
                .using_parameters
                .iter()
                .any(|name| fact_mentions_name(requirement, name))
        {
            continue;
        }
        if introduced_parameters
            .iter()
            .any(|parameter| parameter == fact_subject(requirement))
        {
            context.add_fact(substitute_fact(requirement, &substitutions));
        }
    }
}

fn assume_declaration_statement(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    // An assumed declaration — a `when: x is \real` line — is never checked, so
    // like `assume_fact_expression` it needs its own type-info hook.
    record_declaration_line_types(statement, context, registry);
    let established = establish_labeled_declaration_statement(
        statement, context, path, locator, registry, event_log,
    );
    declare_inferred_parameters(statement, context, path, locator, registry, event_log);
    let preexisting_variadic_lengths = collect_preexisting_variadic_lengths(&statement.subject, context);
    declare_is_subject(&statement.subject, context);
    register_variadic_declaration_index_types(
        &statement.subject,
        &preexisting_variadic_lengths,
        context,
        path,
        locator,
        registry,
        event_log,
    );
    if let Some(expansion) = &statement.expansion {
        declare_is_subject(expansion, context);
    }
    if !established {
        if let Some(relation) = &statement.relation {
            check_declaration_relation(relation, context, path, locator, registry, event_log);
        }
        assume_function_declaration_parameter_specs(statement, context, registry);
        check_declaration_spec_facts_supported(
            statement, context, path, locator, registry, event_log,
        );
        check_declaration_definition(statement, context, path, locator, registry, event_log);
    }
    register_declaration_collection_literal(statement, context);
    register_declaration_symbol_binding(statement, context);
    if let Some((left, right)) = declaration_substitution(statement) {
        let right = context.reduce_value_for_in_key(&right);
        context.add_substitution(left, right);
    }
    for fact in facts_from_declaration_statement_in_context(statement, context) {
        context.add_fact(fact);
    }
    assume_destructured_declaration_components(statement, context, registry);
}

/// Gives the parameters of a function-form declaration the input facts supplied
/// by its declared function type. This lets a definition body use the same
/// assumptions as a call site: `S(n_) is \function:on{N}:to{N}` establishes
/// `n "in" N` while checking the expression that defines `S(n_)`.
fn assume_function_declaration_parameter_specs(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    let Some(parameters) = single_function_declaration_parameters(&statement.subject) else {
        return;
    };
    let Some(DeclarationRelation::Is(ty)) = &statement.relation else {
        return;
    };
    let Some(declared) =
        fact_from_type_key_assertion(primary_subject_key(&statement.subject), ty, context)
    else {
        return;
    };
    let function_type = std::iter::once(declared.clone())
        .chain(type_instance_output_facts(&declared, context, registry))
        .find(|fact| matches!(fact, TypeFact::FunctionType { .. }));
    let Some(TypeFact::FunctionType {
        inputs,
        variadic_input,
        ..
    }) = function_type
    else {
        return;
    };

    if let Some(input_checks) = function_type_input_checks(&inputs, variadic_input, &parameters) {
        for (input, parameter) in input_checks {
            context.add_fact(instantiate_function_type_spec(input, &parameter));
        }
    } else if variadic_input != FunctionVariadicInput::None && inputs.len() == 1 {
        for parameter in parameters {
            context.add_fact(instantiate_function_type_spec(&inputs[0], &parameter));
        }
    }
}

/// Binds the components of a destructuring declaration `M ::= (X, *) is \T` (a
/// `Defines:` target or a `given:`/`using:` binding): the component types come
/// from `\T`'s stored component types, substituted onto the local names. This is
/// what lets a theorem `given: M ::= (X, *) is \magma` use `X` and `*`. Only
/// `::=` introduces symbols; `:=` requires its right-hand side to already be in
/// scope, so it is deliberately not handled here.
/// The signature whose component types a destructuring binding draws on: the
/// `is` type when the binding states one, otherwise the command its `:=` value
/// comes from.
fn destructured_value_signature(statement: &DeclarationStatement) -> Option<String> {
    if let Some(DeclarationRelation::Is(ty)) = &statement.relation {
        if let TypeExpression::RefinedCommand(command) = ty {
            return Some(shape_for_refined_command_expression(command).signature);
        }
        return key_for_type_expression(ty).map(|(_, signature)| signature);
    }
    let definition = statement.definition.as_ref()?;
    let key = key_for_expression(definition);
    infix_command_signature_and_actuals_from_key(&key)
        .map(|(signature, _)| signature)
        .or_else(|| command_signature_from_key(&key))
}

/// Brings the components of a destructuring binding into scope with their types.
///
/// The type is reached either through an `is` relation — `Y ::= (X, *) is \magma`
/// — or, when the value comes from a `Defines:`/`Realizes:` command, through the
/// `:=` that produces it: `Nb ::= (N, 0, succ) := \von.neumann.naturals`. The
/// second spelling is how a declaration's value is written, so a realization's
/// components are reached the same way an abstract declaration's are.
fn assume_destructured_declaration_components(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    let component_names = statement
        .expansion
        .as_ref()
        .and_then(is_subject_first_form)
        .and_then(form_or_declaration_tuple_form)
        .map(tuple_form_component_names)
        .unwrap_or_default();
    if component_names.is_empty() {
        return;
    }
    let Some(signature) = destructured_value_signature(statement) else {
        return;
    };
    let subject = primary_subject_key(&statement.subject);
    let facts =
        component_type_facts_for_signature(&signature, &subject, &component_names, context, registry);
    if facts.is_empty() {
        return;
    }

    for local in &component_names {
        context.declare_name(local.clone());
    }
    for fact in facts {
        context.add_fact(fact);
    }
    context.add_destructured_components(subject, component_names);
}

fn declare_declaration_statement_subjects(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
) {
    declare_is_subject(&statement.subject, context);
    if let Some(expansion) = &statement.expansion {
        declare_is_subject(expansion, context);
    }
}

fn complete_introduced_declaration_statement(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    declare_inferred_parameters(statement, context, path, locator, registry, event_log);
    if let Some(relation) = &statement.relation {
        check_declaration_relation(relation, context, path, locator, registry, event_log);
    }
    assume_function_declaration_parameter_specs(statement, context, registry);
    check_declaration_definition(statement, context, path, locator, registry, event_log);
    register_declaration_collection_literal(statement, context);
    register_declaration_symbol_binding(statement, context);
    if let Some((left, right)) = declaration_substitution(statement) {
        let right = context.reduce_value_for_in_key(&right);
        context.add_substitution(left, right);
    }
    for fact in facts_from_declaration_statement_in_context(statement, context) {
        context.add_fact(fact);
    }
}

fn register_declaration_collection_literal(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
) {
    if let Some(Expression {
        kind: ExpressionKind::Set(set),
        ..
    }) = &statement.definition
    {
        for subject in declaration_subject_keys(statement) {
            context.add_collection_literal(subject, set.clone());
        }
    }
    if let Some(literal) = statement
        .definition
        .as_ref()
        .and_then(coercion_expression_set_literal)
    {
        for subject in declaration_subject_keys(statement) {
            context.add_collection_literal(subject, literal.clone());
        }
    }
}

fn register_expression_collection_literal(expression: &Expression, context: &mut TypeContext) {
    match &expression.kind {
        ExpressionKind::Set(set) => {
            context.add_collection_literal(key_for_expression(expression), set.clone());
        }
        ExpressionKind::Coercion {
            value: expression, ..
        } => {
            if let ExpressionKind::Set(set) = &expression.kind {
                context.add_collection_literal(key_for_expression(expression), set.clone());
            }
        }
        _ => {}
    }
}

fn coercion_expression_set_literal(expression: &Expression) -> Option<&SetExpression> {
    let ExpressionKind::Coercion {
        value: expression, ..
    } = &expression.kind
    else {
        return None;
    };
    match &expression.kind {
        ExpressionKind::Set(set) => Some(set),
        _ => None,
    }
}

fn check_declaration_relation(
    relation: &DeclarationRelation,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match relation {
        DeclarationRelation::Is(ty) => {
            check_type_expression(ty, context, path, locator, registry, event_log);
        }
        DeclarationRelation::Spec { target, .. } => {
            check_expression(target, context, path, locator, registry, event_log);
        }
        DeclarationRelation::InfixSpec { spec, target } => {
            check_inactive_expression_tail(&spec.tail, context, path, locator, registry, event_log);
            let active_spec = active_infix_spec(spec, context);
            for expression in infix_spec_arguments(&active_spec) {
                check_expression(expression, context, path, locator, registry, event_log);
            }
            check_expression(target, context, path, locator, registry, event_log);
        }
    }
}

fn check_declaration_spec_facts_supported(
    statement: &DeclarationStatement,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let position = match &statement.relation {
        Some(DeclarationRelation::Spec { target, .. }) => spec_target_position(target, locator),
        Some(DeclarationRelation::InfixSpec { target, .. }) => {
            spec_target_position(target, locator)
        }
        _ => None,
    };
    for fact in facts_from_declaration_statement_in_context(statement, context) {
        check_spec_fact_supported(&fact, context, path, position, registry, event_log);
    }
}

fn check_spec_fact_supported(
    fact: &TypeFact,
    context: &TypeContext,
    path: &Path,
    position: Option<SourcePosition>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match fact {
        TypeFact::Spec {
            operator, target, ..
        } => {
            let target = context.normalize_key(target);
            if registry.spec_rules.iter().any(|rule| {
                rule.operator == *operator
                    && spec_rule_applies_to_target(rule, &target, context, registry)
            }) {
                return;
            }

            emit_error(
                event_log,
                path,
                position,
                format!(
                    "Could not validate spec fact `{}`: no provided spec operator `\"{}\"` is available for `{}`",
                    format_fact(&context.normalize_fact(fact)),
                    operator,
                    target
                ),
            );
        }
        TypeFact::InfixSpec {
            signature,
            subject,
            args,
            target,
        } => {
            let Some(definition) = registry.definitions.get(signature) else {
                let resolutions = implicit_refined_infix_spec_resolution(fact, context, registry);
                if !resolutions.is_empty() {
                    for resolution in resolutions {
                        check_command_requirements(
                            &resolution.base_signature,
                            &resolution.base_actuals,
                            None,
                            None,
                            context,
                            path,
                            position,
                            registry,
                            event_log,
                        );
                        check_command_requirements(
                            &resolution.refined_type_signature,
                            &resolution.refined_type_actuals,
                            None,
                            None,
                            context,
                            path,
                            position,
                            registry,
                            event_log,
                        );
                    }
                    return;
                }
                emit_error(
                    event_log,
                    path,
                    position,
                    format!(
                        "Could not validate spec fact `{}`: undefined spec-infix signature `{}`",
                        format_fact(&context.normalize_fact(fact)),
                        signature
                    ),
                );
                return;
            };

            if !matches!(
                definition.kind,
                DefinitionKind::Declares | DefinitionKind::Refines
            ) {
                emit_error(
                    event_log,
                    path,
                    position,
                    format!(
                        "Could not validate spec fact `{}`: spec-infix signature `{}` must be defined by Declares or Refines",
                        format_fact(&context.normalize_fact(fact)),
                        signature
                    ),
                );
                return;
            }

            let mut actuals = Vec::with_capacity(args.len() + 2);
            actuals.push(subject.clone());
            actuals.extend(args.iter().cloned());
            actuals.push(target.clone());
            check_command_requirements(
                signature, &actuals, None, None, context, path, position, registry, event_log,
            );
        }
        _ => {}
    }
}

fn spec_target_position(
    target: &Expression,
    locator: &mut SourceLocator<'_>,
) -> Option<SourcePosition> {
    match &target.kind {
        ExpressionKind::Name(name) => locator.locate_symbol(name),
        _ => None,
    }
}

fn check_is_statement(
    statement: &IsStatement,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    check_is_subject(&statement.subject, context, path, locator, event_log);
    check_type_expression(&statement.ty, context, path, locator, registry, event_log);
}

/// Checks a spec literal (`_ is \real`, `_ "in" \reals`). A spec literal is a
/// value of type `\\specification`; the only extra rule is that a `"op"` target
/// which is a command must name a value (`Defines:`), not a type (`Declares:`).
fn check_spec_literal(
    literal: &SpecLiteral,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match &literal.form {
        SpecLiteralForm::Is(ty) => {
            check_type_expression(ty, context, path, locator, registry, event_log);
        }
        SpecLiteralForm::Spec { target, .. } => {
            check_expression(target, context, path, locator, registry, event_log);
            if let ExpressionKind::Command(_) = &target.kind {
                let target_key = context.normalize_key(&key_for_expression(target));
                if let Some(signature) = command_signature_from_key(&target_key) {
                    if signature_has_kind(&signature, DefinitionKind::Declares, registry) {
                        emit_error(
                            event_log,
                            path,
                            locator.locate_symbol(&signature),
                            format!(
                                "the target of a spec operator must be a value, not the type `{signature}`"
                            ),
                        );
                    }
                }
            }
        }
    }
}

/// Checks `x satisfies spec`: the right-hand side must be provably a
/// `\\specification` (a concrete spec literal, or a variable known to be one).
fn check_satisfies(
    subject: &Expression,
    spec: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    check_expression(subject, context, path, locator, registry, event_log);
    check_expression(spec, context, path, locator, registry, event_log);

    let spec_key = context.normalize_key(&key_for_expression(spec));
    let required = TypeFact::Is {
        subject: spec_key,
        ty: BUILTIN_SPECIFICATION_SIGNATURE.to_owned(),
        signature: BUILTIN_SPECIFICATION_SIGNATURE.to_owned(),
    };
    if !prove_fact(&required, context, registry) {
        emit_error(
            event_log,
            path,
            locator.locate_symbol("satisfies"),
            "`satisfies` requires a specification on the right-hand side".to_owned(),
        );
    }
}

/// The bare parameter name of a function literal's left-hand side (placeholders are
/// already stripped of their trailing `_` at lex time).
fn mapping_parameter_name(subject: &Expression) -> Option<String> {
    match &subject.kind {
        ExpressionKind::Name(name) | ExpressionKind::InferredName(name) => Some(name.clone()),
        _ => None,
    }
}

/// The input specification of a function type, as the fact-spec used to type a
/// function literal's parameter. Handles the structural `->` type and a command
/// type (e.g. `\real.function`) that defines a function.
fn function_input_spec_from_type(
    ty: &TypeExpression,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<FunctionTypeFactSpec> {
    function_input_specs_from_type(ty, context, registry)?
        .into_iter()
        .next()
}

fn function_input_specs_from_type(
    ty: &TypeExpression,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<Vec<FunctionTypeFactSpec>> {
    match ty {
        TypeExpression::Function(function_type) => function_type_inputs_as_facts(function_type),
        TypeExpression::Command(command) => {
            let active = active_command_expression(command, context);
            let shape = shape_for_command_expression(&active);
            let signature = resolved_command_signature(&shape, registry);
            let info = registry.type_infos.get(&signature)?;
            info.outputs.iter().find_map(|fact| match fact {
                TypeFact::FunctionType { inputs, .. } => Some(inputs.clone()),
                _ => None,
            })
        }
        _ => None,
    }
}

fn mapping_pattern_names(expression: &Expression) -> Option<Vec<String>> {
    let mut names = Vec::new();
    collect_mapping_pattern_names(expression, &mut names).then_some(names)
}

fn collect_mapping_pattern_names(expression: &Expression, names: &mut Vec<String>) -> bool {
    match &expression.kind {
        ExpressionKind::Name(name) => {
            names.push(name.clone());
            true
        }
        ExpressionKind::Tuple(elements) => elements.iter().all(|element| match element {
            TupleExpressionElement::Expression(expression) => {
                collect_mapping_pattern_names(expression, names)
            }
            TupleExpressionElement::Operator(_) => false,
        }),
        ExpressionKind::Grouped { expression, .. }
        | ExpressionKind::Labeled { expression, .. }
        | ExpressionKind::IsType {
            subject: expression,
            ..
        }
        | ExpressionKind::IsBuiltinPredicate {
            subject: expression,
            ..
        }
        | ExpressionKind::IsPredicate {
            subject: expression,
            ..
        } => collect_mapping_pattern_names(expression, names),
        ExpressionKind::SpecStatement(statement) | ExpressionKind::SpecPredicate(statement) => {
            collect_mapping_pattern_names(&statement.subject, names)
        }
        ExpressionKind::SpecStatementExpr { subject, .. } => {
            collect_mapping_pattern_names(subject, names)
        }
        _ => false,
    }
}

fn mapping_pattern_elements(expression: &Expression) -> Option<Vec<&Expression>> {
    match &expression.kind {
        ExpressionKind::Tuple(elements) => elements
            .iter()
            .map(|element| match element {
                TupleExpressionElement::Expression(expression) => Some(expression),
                TupleExpressionElement::Operator(_) => None,
            })
            .collect(),
        ExpressionKind::Grouped { expression, .. }
        | ExpressionKind::Labeled { expression, .. }
        | ExpressionKind::IsType {
            subject: expression,
            ..
        } => mapping_pattern_elements(expression),
        _ => None,
    }
}

fn mapping_function_type_for_subject(
    subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<(Vec<FunctionTypeFactSpec>, FunctionVariadicInput)> {
    let subject = context.normalize_key(subject);
    let mut seen = HashSet::new();
    context.facts.iter().find_map(|fact| {
        mapping_function_type_from_fact(fact, &subject, context, registry, &mut seen)
    })
}

fn mapping_function_type_from_fact(
    fact: &TypeFact,
    subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
) -> Option<(Vec<FunctionTypeFactSpec>, FunctionVariadicInput)> {
    let fact = context.normalize_fact(fact);
    if !seen.insert(fact.clone()) || context.normalize_key(fact_subject(&fact)) != subject {
        return None;
    }
    if let TypeFact::FunctionType {
        inputs,
        variadic_input,
        ..
    } = &fact
    {
        return Some((inputs.clone(), *variadic_input));
    }

    for output in type_instance_output_facts(&fact, context, registry) {
        if let Some(function_type) =
            mapping_function_type_from_fact(&output, subject, context, registry, seen)
        {
            return Some(function_type);
        }
    }
    for extended in reduce_extension_fact(&fact, context, registry) {
        if let Some(function_type) =
            mapping_function_type_from_fact(&extended, subject, context, registry, seen)
        {
            return Some(function_type);
        }
    }
    None
}

fn type_instance_output_facts(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let (subject, signature, actuals) = match fact {
        TypeFact::Is {
            subject,
            ty,
            signature,
        } => {
            let Some(actuals) = actuals_for_type_key(signature, ty) else {
                return Vec::new();
            };
            (subject, signature, actuals)
        }
        TypeFact::RefinedIs {
            subject,
            ty,
            signature,
            ..
        } => {
            let Some(actuals) = actuals_for_refined_type_key(signature, ty) else {
                return Vec::new();
            };
            (subject, signature, actuals)
        }
        _ => return Vec::new(),
    };
    defined_output_facts_for_signature(signature, &actuals, subject, context, registry)
}

/// Checks a function literal `(x_ is \real) => x_ + 1`: the parameter is bound to
/// its spec's type, then the body is checked in that extended scope. `expected` is
/// the declared type (from an enclosing `is`) used to infer a bare parameter's
/// spec; without it a bare parameter is an error.
fn check_mapping_expression(
    expression: &Expression,
    expected: Option<&TypeExpression>,
    expected_subject: Option<&str>,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let ExpressionKind::Mapping { lhs, rhs } = &expression.kind else {
        return;
    };

    // Peel `(...)`/labels off the parameter binder.
    let mut binder = lhs.as_ref();
    while let ExpressionKind::Grouped { expression, .. }
    | ExpressionKind::Labeled { expression, .. } = &binder.kind
    {
        binder = expression;
    }

    if let Some(parameters) = mapping_pattern_names(binder)
        && parameters.len() > 1
        && let Some((inputs, variadic_input)) = expected
            .and_then(|ty| {
                function_input_specs_from_type(ty, context, registry)
                    .map(|inputs| (inputs, FunctionVariadicInput::None))
            })
            .or_else(|| {
                expected_subject.and_then(|subject| {
                    mapping_function_type_for_subject(subject, context, registry)
                })
            })
    {
        let mut child = context.clone();
        for parameter in parameters {
            child.declare_name(parameter);
        }
        if variadic_input == FunctionVariadicInput::Tuple && inputs.len() == 1 {
            child.add_fact(instantiate_function_type_spec(
                &inputs[0],
                &key_for_expression(binder),
            ));
        } else if let Some(elements) = mapping_pattern_elements(binder)
            && let element_keys = elements
                .iter()
                .map(|element| key_for_expression(element))
                .collect::<Vec<_>>()
            && let Some(input_checks) =
                function_type_input_checks(&inputs, variadic_input, &element_keys)
        {
            for (input, element_key) in input_checks {
                child.add_fact(instantiate_function_type_spec(input, &element_key));
            }
        } else {
            emit_error(
                event_log,
                path,
                locator.locate_symbol("=>"),
                "function literal pattern does not match the function input shape".to_owned(),
            );
        }
        let child = context_with_spec_reductions(&child, registry);
        check_expression(rhs, &child, path, locator, registry, event_log);
        return;
    }

    // In the compact binder `x_, y_, z_ is T`, the trailing type applies to
    // every parameter. This is the mapping literal spelling used by commands
    // whose overload selects one or more of those parameters.
    if let Some(parameters) = mapping_pattern_names(binder)
        && parameters.len() > 1
        && let Some(ty) = mapping_pattern_shared_type(binder)
        && let Some((ty_key, signature)) = key_for_type_expression(ty)
    {
        check_type_expression(ty, context, path, locator, registry, event_log);
        let mut child = context.clone();
        for parameter in parameters {
            child.declare_name(parameter.clone());
            child.add_fact(TypeFact::Is {
                subject: parameter,
                ty: ty_key.clone(),
                signature: signature.clone(),
            });
        }
        let child = context_with_spec_reductions(&child, registry);
        check_expression(rhs, &child, path, locator, registry, event_log);
        return;
    }

    let (parameter, explicit_spec): (Option<String>, Option<FunctionTypeFactSpec>) = match &binder
        .kind
    {
        ExpressionKind::IsType { subject, ty } => {
            check_type_expression(ty, context, path, locator, registry, event_log);
            let spec =
                key_for_type_expression(ty).map(|(ty_key, signature)| FunctionTypeFactSpec::Is {
                    ty: ty_key,
                    signature,
                });
            (mapping_parameter_name(subject), spec)
        }
        ExpressionKind::SpecStatement(statement) => (
            mapping_parameter_name(&statement.subject),
            Some(FunctionTypeFactSpec::Spec {
                operator: statement.operator.clone(),
                target: statement.name.clone(),
            }),
        ),
        ExpressionKind::SpecStatementExpr {
            subject,
            operator,
            target,
        } => {
            check_expression(target, context, path, locator, registry, event_log);
            (
                mapping_parameter_name(subject),
                Some(FunctionTypeFactSpec::Spec {
                    operator: operator.clone(),
                    target: context.normalize_key(&key_for_expression(target)),
                }),
            )
        }
        ExpressionKind::Name(name) | ExpressionKind::InferredName(name) => {
            (Some(name.clone()), None)
        }
        _ => (None, None),
    };

    let Some(parameter) = parameter else {
        emit_error(
            event_log,
            path,
            locator.locate_symbol("=>"),
            "a function literal parameter must be a name with a spec, e.g. `(x_ is ...)`"
                .to_owned(),
        );
        check_expression(rhs, context, path, locator, registry, event_log);
        return;
    };

    // Resolve the parameter's spec: explicit, else inferred from the expected type.
    let spec = explicit_spec
        .or_else(|| expected.and_then(|ty| function_input_spec_from_type(ty, context, registry)));

    let mut child = context.clone();
    child.declare_name(parameter.clone());
    match spec {
        Some(spec) => child.add_fact(instantiate_function_type_spec(&spec, &parameter)),
        None => emit_error(
            event_log,
            path,
            locator.locate_symbol(&parameter),
            format!(
                "function literal parameter `{parameter}` needs a spec (e.g. `(x_ is ...)`) unless the type is known from an `is`"
            ),
        ),
    }
    check_expression(rhs, &child, path, locator, registry, event_log);
}

fn mapping_pattern_shared_type(expression: &Expression) -> Option<&TypeExpression> {
    match &expression.kind {
        ExpressionKind::IsType { subject, ty }
            if mapping_pattern_names(subject).is_some_and(|names| names.len() > 1) =>
        {
            Some(ty)
        }
        ExpressionKind::Tuple(_) => {
            mapping_pattern_elements(expression)?
                .last()
                .and_then(|element| match &element.kind {
                    ExpressionKind::IsType { ty, .. } => Some(ty),
                    _ => None,
                })
        }
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            mapping_pattern_shared_type(expression)
        }
        _ => None,
    }
}

fn check_expression(
    expression: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    record_line_types(expression, context, registry);
    match &expression.kind {
        // An inferred parameter is declared into scope by the assume phase
        // (`declare_inferred_parameters`); by the time the check pass revisits it,
        // the name is in scope, so it is checked exactly like a plain `Name`. In a
        // genuinely check-only position it is not in scope and surfaces the usual
        // "Unrecognized symbol" error.
        ExpressionKind::Name(name) | ExpressionKind::InferredName(name) => {
            check_name(name, context, path, locator, event_log);
        }
        ExpressionKind::VariadicSlice(slice) => {
            check_variadic_slice_names(slice, context, path, locator, event_log);
            emit_error(
                event_log,
                path,
                locator.locate_symbol(&slice.name),
                "a variadic slice is only valid with `:=`, `=`, `!=`, `is`, `is?`, a quoted specification operator, command or function arguments, `map`, or a reduce builtin".to_owned(),
            );
        }
        ExpressionKind::VariadicAssignment { target, value } => {
            check_variadic_slice_names(target, context, path, locator, event_log);
            check_variadic_operand(value, context, path, locator, registry, event_log);
            check_matching_variadic_slices(target, value, path, locator, event_log);
        }
        ExpressionKind::FunctionCall { name, arguments } => {
            if let Some((alias_key, expanded)) =
                expand_local_function_alias(name, arguments, context)
                && let Some(child) = context.activate_local_alias(alias_key)
            {
                check_expression(&expanded, &child, path, locator, registry, event_log);
                return;
            }
            let function_types = function_type_facts_for_subject(name, context, registry);
            let has_disambiguation =
                has_function_call_disambiguation(name, arguments.len(), registry);
            if !has_disambiguation || !function_types.is_empty() {
                check_name(name, context, path, locator, event_log);
            }
            for argument in arguments {
                check_variadic_operand(argument, context, path, locator, registry, event_log);
            }
            if function_types.is_empty() {
                if !check_provided_callable_owner_function(
                    name, arguments, context, path, locator, registry, event_log,
                ) {
                    check_disambiguated_function_call(
                        name, arguments, context, path, locator, registry, event_log,
                    );
                }
            } else {
                check_function_call_inputs(
                    name, arguments, context, path, locator, registry, event_log,
                );
            }
        }
        ExpressionKind::FunctionNamedCall { name, elements } => {
            check_name(name, context, path, locator, event_log);
            for element in elements {
                check_expression(
                    &element.expression,
                    context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
            }
        }
        ExpressionKind::MemberCall {
            owner,
            name,
            arguments,
        } => {
            check_expression(owner, context, path, locator, registry, event_log);
            for argument in arguments {
                check_variadic_operand(argument, context, path, locator, registry, event_log);
            }
            check_provided_member(
                owner, name, arguments, context, path, locator, registry, event_log,
            );
        }
        ExpressionKind::MemberAccess { owner, name } => {
            check_expression(owner, context, path, locator, registry, event_log);
            check_provided_member(
                owner,
                name,
                &[],
                context,
                path,
                locator,
                registry,
                event_log,
            );
        }
        ExpressionKind::Tuple(elements) => {
            for element in elements {
                if let TupleExpressionElement::Expression(expression) = element {
                    check_expression(expression, context, path, locator, registry, event_log);
                }
            }
        }
        ExpressionKind::Set(set) => {
            let mut child = context.clone();
            declare_set_target(&set.target, &mut child);
            for spec in &set.specs {
                assume_fact_expression(spec, &mut child, path, locator, registry, event_log);
                if let Some(fact) = fact_from_expression_in_context(spec, &child) {
                    child.add_fact(fact);
                }
            }
            if let SetTargetKind::Expression { expression, .. } = &set.target.kind {
                check_expression(expression, &child, path, locator, registry, event_log);
            }
            if let Some(predicate) = &set.predicate {
                check_set_predicate(predicate, &mut child, path, locator, registry, event_log);
            }
        }
        ExpressionKind::Grouped { expression, .. } => {
            check_expression(expression, context, path, locator, registry, event_log);
        }
        ExpressionKind::Labeled { expression, label } => {
            if !establish_labeled_expression(
                label, expression, context, path, locator, registry, event_log,
            ) {
                check_expression(expression, context, path, locator, registry, event_log);
            }
        }
        ExpressionKind::Prefix {
            operator,
            expression,
        } => {
            if let Some(call) = named_prefix_operator_desugaring(operator, expression) {
                check_expression(&call, context, path, locator, registry, event_log);
            } else {
                check_expression(expression, context, path, locator, registry, event_log);
                check_disambiguated_prefix(
                    operator, expression, context, path, locator, registry, event_log,
                );
                check_provided_prefix_operator(
                    operator, expression, context, path, locator, registry, event_log,
                );
            }
        }
        ExpressionKind::Postfix {
            expression,
            operator,
        } => {
            let call = postfix_operator_desugaring(expression, operator);
            check_expression(&call, context, path, locator, registry, event_log);
        }
        ExpressionKind::SubsetCall(subset) => {
            check_subset_call(subset, context, path, locator, registry, event_log);
        }
        ExpressionKind::IndexedCall(call) => {
            check_name(&call.target, context, path, locator, event_log);
            for index in &call.indices {
                check_expression(index, context, path, locator, registry, event_log);
                check_variadic_index_expression(
                    &call.target,
                    index,
                    context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
            }
        }
        ExpressionKind::Command(command) => {
            check_command_expression(command, context, path, locator, registry, event_log);
            let active_command = active_command_expression(command, context);
            check_command_argument_expressions(
                &active_command,
                context,
                path,
                locator,
                registry,
                event_log,
            );
        }
        ExpressionKind::BuiltinCommand(command) => {
            check_builtin_command_expression(command, context, path, locator, registry, event_log);
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            check_expression(left, context, path, locator, registry, event_log);
            check_infix_command(
                left, command, right, context, path, locator, registry, event_log,
            );
            let active_command = active_infix_command(command, context);
            for expression in infix_command_arguments(&active_command) {
                check_variadic_operand(expression, context, path, locator, registry, event_log);
            }
            check_expression(right, context, path, locator, registry, event_log);
        }
        ExpressionKind::InfixSpecStatement { left, spec, right } => {
            check_expression(left, context, path, locator, registry, event_log);
            check_inactive_expression_tail(&spec.tail, context, path, locator, registry, event_log);
            let active_spec = active_infix_spec(spec, context);
            for expression in infix_spec_arguments(&active_spec) {
                check_expression(expression, context, path, locator, registry, event_log);
            }
            check_expression(right, context, path, locator, registry, event_log);
            if let Some(fact) =
                fact_from_infix_spec_statement_in_context(left, spec, right, context)
            {
                check_spec_fact_supported(
                    &fact,
                    context,
                    path,
                    locator.locate_reference(&shape_for_infix_spec(&active_spec)),
                    registry,
                    event_log,
                );
            }
        }
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => {
            if let Some(slice) =
                direct_variadic_slice(left).or_else(|| direct_variadic_slice(right))
            {
                if !variadic_binary_operator_supported(operator) {
                    emit_error(
                        event_log,
                        path,
                        locator.locate_symbol(&slice.name),
                        "variadic slices only support the binary operators `=` and `!=`".to_owned(),
                    );
                }
                check_variadic_operand(left, context, path, locator, registry, event_log);
                check_variadic_operand(right, context, path, locator, registry, event_log);
                if let Some(left_slice) = direct_variadic_slice(left) {
                    check_matching_variadic_slices(left_slice, right, path, locator, event_log);
                }
                return;
            }
            if let Some(call) =
                binary_operator_application_desugaring(left, operator, right, context)
            {
                check_expression(&call, context, path, locator, registry, event_log);
            } else {
                check_expression(left, context, path, locator, registry, event_log);
                check_expression(right, context, path, locator, registry, event_log);
                let resolved_from_provided = check_provided_binary_operator(
                    left, operator, right, context, path, locator, registry, event_log,
                );
                if !resolved_from_provided && !binary_operator_uses_provided_by_default(operator) {
                    check_disambiguated_binary(
                        left, operator, right, context, path, locator, registry, event_log,
                    );
                }
            }
        }
        ExpressionKind::SpecStatement(statement) => {
            check_variadic_operand(
                &statement.subject,
                context,
                path,
                locator,
                registry,
                event_log,
            );
            check_name(&statement.name, context, path, locator, event_log);
            check_function_call_spec_result(statement, context, path, locator, registry, event_log);
            if let Some(fact) = fact_from_expression(expression) {
                check_spec_fact_supported(
                    &fact,
                    context,
                    path,
                    locator.locate_symbol(&statement.name),
                    registry,
                    event_log,
                );
            }
        }
        ExpressionKind::SpecPredicate(statement) => {
            check_variadic_operand(
                &statement.subject,
                context,
                path,
                locator,
                registry,
                event_log,
            );
            check_name(&statement.name, context, path, locator, event_log);
            let fact = TypeFact::Spec {
                subject: key_for_expression(&statement.subject),
                operator: statement.operator.clone(),
                target: statement.name.clone(),
            };
            check_spec_fact_supported(
                &fact,
                context,
                path,
                locator.locate_symbol(&statement.name),
                registry,
                event_log,
            );
        }
        ExpressionKind::SpecStatementExpr {
            subject,
            operator,
            target,
        } => {
            check_variadic_operand(subject, context, path, locator, registry, event_log);
            check_expression(target, context, path, locator, registry, event_log);
            if let Some(fact) = fact_from_expression(expression) {
                check_spec_fact_supported(
                    &fact,
                    context,
                    path,
                    locator.locate_symbol(operator),
                    registry,
                    event_log,
                );
            }
        }
        ExpressionKind::SpecLiteral(literal) => {
            check_spec_literal(literal, context, path, locator, registry, event_log);
        }
        ExpressionKind::Satisfies { subject, spec } => {
            check_satisfies(subject, spec, context, path, locator, registry, event_log);
        }
        ExpressionKind::Mapping { .. } => {
            // No expected type here, so a bare-parameter mapping (no spec) is an error.
            check_mapping_expression(
                expression, None, None, context, path, locator, registry, event_log,
            );
        }
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => {
            check_expression(subject, context, path, locator, registry, event_log);
            check_expression(collection, context, path, locator, registry, event_log);
        }
        ExpressionKind::FreshFor { symbol, target } => {
            check_expression(symbol, context, path, locator, registry, event_log);
            let already_failed_symbol = match &symbol.kind {
                ExpressionKind::Name(name) => !is_literal_name(name) && !context.has_name(name),
                ExpressionKind::BuiltinCommand(command) => {
                    format_chain(&command.chain) == "symbol"
                }
                _ => false,
            };
            if !already_failed_symbol && !expression_is_symbol_typed(symbol, context, registry) {
                let symbol_key = key_for_expression(symbol);
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(&symbol_key),
                    format!(
                        "Left-hand side of `freshFor` must have type `\\\\symbol`, found `{symbol_key}`"
                    ),
                );
            }
            check_expression(target, context, path, locator, registry, event_log);
            let already_failed_target = match &target.kind {
                ExpressionKind::Name(name) => !is_literal_name(name) && !context.has_name(name),
                ExpressionKind::BuiltinCommand(command) => {
                    format_chain(&command.chain) == "symbolicForm"
                }
                _ => false,
            };
            if !already_failed_target
                && !expression_is_symbolic_form_typed(target, context, registry)
            {
                let target_key = key_for_expression(target);
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(&target_key),
                    format!(
                        "Right-hand side of `freshFor` must have type `\\\\symbolicForm`, found `{target_key}` (wrap expressions or labels in `\\\\symbolicForm:of{{...}}`)"
                    ),
                );
            }
        }
        ExpressionKind::IsPredicate { subject, command }
        | ExpressionKind::IsNotPredicate { subject, command } => {
            check_variadic_operand(subject, context, path, locator, registry, event_log);
            check_command_predicate(command, context, path, locator, registry, event_log);
        }
        ExpressionKind::IsBuiltinPredicate { subject, ty } => {
            check_builtin_type_predicate(
                subject, ty, false, context, path, locator, registry, event_log,
            );
        }
        ExpressionKind::IsNotBuiltinPredicate { subject, ty } => {
            check_builtin_type_predicate(
                subject, ty, true, context, path, locator, registry, event_log,
            );
        }
        ExpressionKind::IsRefinedPredicate { subject, command }
        | ExpressionKind::IsNotRefinedPredicate { subject, command } => {
            check_variadic_operand(subject, context, path, locator, registry, event_log);
            check_refined_command_expression(command, context, path, locator, registry, event_log);
            let active_command = active_refined_command_expression(command, context);
            for expression in refined_command_expression_arguments(&active_command) {
                check_variadic_operand(expression, context, path, locator, registry, event_log);
            }
        }
        ExpressionKind::IsType { subject, ty } => {
            check_variadic_operand(subject, context, path, locator, registry, event_log);
            check_type_expression(ty, context, path, locator, registry, event_log);
            if direct_variadic_slice(subject).is_none() {
                check_function_call_result(
                    subject, ty, context, path, locator, registry, event_log,
                );
            }
        }
        ExpressionKind::Coercion { ty, value } => {
            check_expression(value, context, path, locator, registry, event_log);
            check_type_expression(ty, context, path, locator, registry, event_log);
            check_coercion_expression(value, ty, context, path, locator, registry, event_log);
        }
    }
}

/// Expands a plain function-form alias such as `twice(x_) :=> x_ * x_` at its
/// use site. Alias bodies are checked after substituting the proof's actual
/// arguments, so symbols and command requirements are validated in the same
/// inherited context as the surrounding prose fragment.
fn expand_local_function_alias(
    name: &str,
    arguments: &[Expression],
    context: &TypeContext,
) -> Option<(String, Expression)> {
    for alias in context.local_expression_aliases.iter() {
        let ExpressionAliasLhs::Form(form) = &alias.lhs else {
            continue;
        };
        let FormOrDeclarationKind::FunctionDeclaration { form, .. } = &form.kind else {
            continue;
        };
        if form.name != name
            || form.magnetic_placeholder.is_some()
            || form.variadic_parameter.is_some()
        {
            continue;
        }
        let parameters = function_form_parameters(form);
        if parameters.len() != arguments.len() {
            continue;
        }
        let substitutions = parameters
            .into_iter()
            .zip(arguments.iter().cloned())
            .collect::<HashMap<_, _>>();
        let key = format!("{name}/{}", arguments.len());
        return Some((
            key,
            substitute_expression(&alias.expression, &substitutions),
        ));
    }
    None
}

fn direct_variadic_slice(expression: &Expression) -> Option<&VariadicSlice> {
    match &expression.kind {
        ExpressionKind::VariadicSlice(slice) => Some(slice),
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            direct_variadic_slice(expression)
        }
        _ => None,
    }
}

fn variadic_slice_referenced_names(slice: &VariadicSlice) -> Vec<String> {
    let mut names = slice
        .start
        .iter()
        .filter(|start| !is_literal_name(start))
        .chain(slice.index.iter())
        .chain(slice.end.iter())
        .cloned()
        .collect::<Vec<_>>();
    if let Some(dimensions) = &slice.dimensions {
        for axis in [&dimensions.rows, &dimensions.columns] {
            match axis {
                VariadicSliceAxis::All => {}
                VariadicSliceAxis::Index(index) => names.push(index.clone()),
                VariadicSliceAxis::Range { start, index, end } => {
                    names.push(start.clone());
                    names.extend(index.iter().cloned());
                    names.push(end.clone());
                }
            }
        }
    }
    names
}

fn check_variadic_slice_names(
    slice: &VariadicSlice,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    check_name(&slice.name, context, path, locator, event_log);
    if let Some(dimensions) = &slice.dimensions {
        for axis in [&dimensions.rows, &dimensions.columns] {
            match axis {
                VariadicSliceAxis::All => {}
                VariadicSliceAxis::Index(index) => {
                    check_name(index, context, path, locator, event_log)
                }
                VariadicSliceAxis::Range { start, end, .. } => {
                    check_name(start, context, path, locator, event_log);
                    check_name(end, context, path, locator, event_log);
                }
            }
        }
        return;
    }
    if let Some(start) = &slice.start {
        check_name(start, context, path, locator, event_log);
    }
    if let Some(end) = &slice.end {
        check_name(end, context, path, locator, event_log);
    }
}

fn check_variadic_operand(
    expression: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if let Some(slice) = direct_variadic_slice(expression) {
        check_variadic_slice_names(slice, context, path, locator, event_log);
    } else {
        check_expression(expression, context, path, locator, registry, event_log);
    }
}

fn variadic_binary_operator_supported(operator: &BinaryOperator) -> bool {
    matches!(operator, BinaryOperator::Equality(_))
        || matches!(operator, BinaryOperator::Special(operator) if operator.text == "!=")
}

fn check_matching_variadic_slices(
    left: &VariadicSlice,
    right: &Expression,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    let Some(right) = direct_variadic_slice(right) else {
        return;
    };
    if left.start == right.start
        && left.index == right.index
        && left.end == right.end
        && left.dimensions == right.dimensions
    {
        return;
    }
    emit_error(
        event_log,
        path,
        locator.locate_symbol(&right.name),
        "paired variadic slices must use exactly the same start, index binder, and end".to_owned(),
    );
}

/// Checks `\ty@value`.
fn check_coercion_expression(
    value: &Expression,
    ty: &TypeExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if matches!(value.kind, ExpressionKind::Set(_)) {
        return;
    }
    let Some(required) = fact_from_type_assertion_in_context(value, ty, context) else {
        return;
    };
    if prove_fact(&required, context, registry) {
        return;
    }

    emit_error(
        event_log,
        path,
        cast_expression_position(value, context, locator),
        format!("Could not coerce `{}`", format_coercion_expression(ty, value)),
    );
}

fn context_with_cast_expression_facts<'a>(
    expressions: impl IntoIterator<Item = &'a Expression>,
    context: &TypeContext,
) -> TypeContext {
    let mut child = context.clone();
    for expression in expressions {
        add_cast_expression_facts(expression, &mut child);
    }
    child
}

/// Clones `context` and materializes the `is`-facts implied by its specification
/// facts (`y "in" M` -> `y is \magma.element:of{M}`) so that owner-type matching
/// via `has_type_signature` sees a value's reduced type. Reductions run through
/// the existing `reduce_spec_or_member_fact`, which is cycle-guarded.
fn context_with_spec_reductions(
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> TypeContext {
    let mut child = context.clone();
    let mut known = child.facts.iter().cloned().collect::<HashSet<_>>();
    let mut index = 0;
    while index < child.facts.len() {
        let fact = child.facts[index].clone();
        index += 1;
        if !matches!(fact, TypeFact::Spec { .. } | TypeFact::MemberOf { .. }) {
            continue;
        }
        let mut seen = HashSet::new();
        for reduced in reduce_spec_or_member_fact(&fact, &child, registry, &mut seen) {
            let reduced = child.normalize_fact(&reduced);
            if known.insert(reduced.clone()) {
                child.add_fact(reduced);
            }
        }
    }
    child
}

fn add_cast_expression_facts(expression: &Expression, context: &mut TypeContext) {
    match &expression.kind {
        ExpressionKind::Name(_)
        | ExpressionKind::InferredName(_)
        | ExpressionKind::VariadicSlice(_)
        | ExpressionKind::SubsetCall(_) => {}
        ExpressionKind::IndexedCall(call) => {
            for index in &call.indices {
                add_cast_expression_facts(index, context);
            }
        }
        ExpressionKind::VariadicAssignment { value, .. } => {
            add_cast_expression_facts(value, context);
        }
        ExpressionKind::FunctionCall { arguments, .. } => {
            for argument in arguments {
                add_cast_expression_facts(argument, context);
            }
        }
        ExpressionKind::FunctionNamedCall { elements, .. } => {
            for element in elements {
                add_cast_expression_facts(&element.expression, context);
            }
        }
        ExpressionKind::MemberCall {
            owner, arguments, ..
        } => {
            add_cast_expression_facts(owner, context);
            for argument in arguments {
                add_cast_expression_facts(argument, context);
            }
        }
        ExpressionKind::MemberAccess { owner, .. } => add_cast_expression_facts(owner, context),
        ExpressionKind::Tuple(elements) => {
            for element in elements {
                if let TupleExpressionElement::Expression(expression) = element {
                    add_cast_expression_facts(expression, context);
                }
            }
        }
        ExpressionKind::Set(set) => {
            for spec in &set.specs {
                add_cast_expression_facts(spec, context);
            }
            if let Some(predicate) = &set.predicate {
                add_cast_set_predicate_facts(predicate, context);
            }
        }
        ExpressionKind::Grouped { expression, .. }
        | ExpressionKind::Labeled { expression, .. }
        | ExpressionKind::Prefix { expression, .. }
        | ExpressionKind::Postfix { expression, .. } => {
            add_cast_expression_facts(expression, context)
        }
        ExpressionKind::Command(command) => {
            add_command_context_cast_facts(command.context.as_ref(), context);
            for expression in command_expression_arguments(command) {
                add_cast_expression_facts(expression, context);
            }
        }
        ExpressionKind::BuiltinCommand(command) => add_builtin_command_cast_facts(command, context),
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            add_cast_expression_facts(left, context);
            for expression in infix_command_arguments(command) {
                add_cast_expression_facts(expression, context);
            }
            add_cast_expression_facts(right, context);
        }
        ExpressionKind::InfixSpecStatement { left, spec, right } => {
            add_cast_expression_facts(left, context);
            for expression in infix_spec_arguments(spec) {
                add_cast_expression_facts(expression, context);
            }
            add_cast_expression_facts(right, context);
        }
        ExpressionKind::Binary { left, right, .. } => {
            add_cast_expression_facts(left, context);
            add_cast_expression_facts(right, context);
        }
        ExpressionKind::SpecStatement(statement) | ExpressionKind::SpecPredicate(statement) => {
            add_cast_expression_facts(&statement.subject, context);
        }
        ExpressionKind::SpecStatementExpr {
            subject, target, ..
        } => {
            add_cast_expression_facts(subject, context);
            add_cast_expression_facts(target, context);
        }
        ExpressionKind::SpecLiteral(literal) => match &literal.form {
            SpecLiteralForm::Is(ty) => add_cast_type_expression_facts(ty, context),
            SpecLiteralForm::Spec { target, .. } => add_cast_expression_facts(target, context),
        },
        ExpressionKind::Satisfies { subject, spec } => {
            add_cast_expression_facts(subject, context);
            add_cast_expression_facts(spec, context);
        }
        ExpressionKind::Mapping { lhs, rhs } => {
            add_cast_expression_facts(lhs, context);
            add_cast_expression_facts(rhs, context);
        }
        ExpressionKind::IsPredicate { subject, command }
        | ExpressionKind::IsNotPredicate { subject, command } => {
            add_cast_expression_facts(subject, context);
            add_command_context_cast_facts(command.context.as_ref(), context);
            for expression in command_expression_arguments(command) {
                add_cast_expression_facts(expression, context);
            }
        }
        ExpressionKind::IsBuiltinPredicate { subject, ty }
        | ExpressionKind::IsNotBuiltinPredicate { subject, ty }
        | ExpressionKind::IsType { subject, ty } => {
            add_cast_expression_facts(subject, context);
            add_cast_type_expression_facts(ty, context);
        }
        ExpressionKind::IsRefinedPredicate { subject, command }
        | ExpressionKind::IsNotRefinedPredicate { subject, command } => {
            add_cast_expression_facts(subject, context);
            for expression in refined_command_expression_arguments(command) {
                add_cast_expression_facts(expression, context);
            }
        }
        ExpressionKind::Coercion { ty, value, .. } => {
            add_cast_expression_facts(value, context);
            add_cast_type_expression_facts(ty, context);
            register_expression_collection_literal(value, context);
            if let Some(fact) = fact_from_type_assertion_in_context(value, ty, context) {
                let normalized = context.normalize_fact(&fact);
                context.add_fact(normalized);
            }
        }
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => {
            add_cast_expression_facts(subject, context);
            add_cast_expression_facts(collection, context);
        }
        ExpressionKind::FreshFor { symbol, target } => {
            add_cast_expression_facts(symbol, context);
            add_cast_expression_facts(target, context);
        }
    }
}

fn add_cast_set_predicate_facts(predicate: &SetPredicate, context: &mut TypeContext) {
    match predicate {
        SetPredicate::Expression(expression) => add_cast_expression_facts(expression, context),
        SetPredicate::Definition { value, .. } => add_cast_expression_facts(value, context),
    }
}

fn add_cast_type_expression_facts(ty: &TypeExpression, context: &mut TypeContext) {
    match ty {
        TypeExpression::Builtin { .. } | TypeExpression::Parameter { .. } => {}
        TypeExpression::Command(command) => {
            add_command_context_cast_facts(command.context.as_ref(), context);
            for expression in command_expression_arguments(command) {
                add_cast_expression_facts(expression, context);
            }
        }
        TypeExpression::RefinedCommand(command) => {
            for expression in refined_command_expression_arguments(command) {
                add_cast_expression_facts(expression, context);
            }
        }
        TypeExpression::Tuple(tuple) => {
            for spec in &tuple.elements {
                add_cast_function_type_spec_facts(spec, context);
            }
        }
        TypeExpression::Set(set) => match &set.element {
            SetTypeElement::Spec(spec) => add_cast_function_type_spec_facts(spec, context),
            SetTypeElement::Tuple(tuple) => {
                for spec in &tuple.elements {
                    add_cast_function_type_spec_facts(spec, context);
                }
            }
        },
        TypeExpression::Function(function_type) => {
            for spec in function_type
                .inputs
                .iter()
                .chain(std::iter::once(&function_type.output))
            {
                add_cast_function_type_spec_facts(spec, context);
            }
        }
    }
}

fn add_cast_function_type_spec_facts(spec: &FunctionTypeSpec, context: &mut TypeContext) {
    match &spec.kind {
        FunctionTypeSpecKind::Is(ty) => add_cast_type_expression_facts(ty, context),
        FunctionTypeSpecKind::Spec { target, .. } => add_cast_expression_facts(target, context),
    }
}

fn add_builtin_command_cast_facts(command: &BuiltinCommandExpression, context: &mut TypeContext) {
    for argument in builtin_head_arguments(command) {
        add_builtin_command_argument_cast_facts(argument, context);
    }
    for tail in &command.tail {
        for argument in builtin_args_arguments(&tail.args) {
            add_builtin_command_argument_cast_facts(argument, context);
        }
    }
}

fn add_builtin_command_argument_cast_facts(
    argument: &BuiltinCommandArgument,
    context: &mut TypeContext,
) {
    match argument {
        BuiltinCommandArgument::Text(_) | BuiltinCommandArgument::LabelRef(_) => {}
        BuiltinCommandArgument::Declaration(statement) => {
            add_declaration_statement_cast_facts(statement, context);
        }
        BuiltinCommandArgument::Expression(expression) => {
            add_cast_expression_facts(expression, context)
        }
    }
}

fn add_command_context_cast_facts(
    command_context: Option<&CommandContext>,
    context: &mut TypeContext,
) {
    let Some(command_context) = command_context else {
        return;
    };
    for argument in &command_context.arguments {
        match argument {
            CommandContextArgument::Assignment { value, .. }
            | CommandContextArgument::Expression(value) => {
                add_cast_expression_facts(value, context);
            }
            CommandContextArgument::Declaration(statement) => {
                add_declaration_statement_cast_facts(statement, context);
            }
            CommandContextArgument::Text(_) => {}
        }
    }
}

fn add_declaration_statement_cast_facts(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
) {
    if let Some(definition) = &statement.definition {
        add_cast_expression_facts(definition, context);
    }
    if let Some(relation) = &statement.relation {
        add_declaration_relation_cast_facts(relation, context);
    }
}

fn add_declaration_relation_cast_facts(relation: &DeclarationRelation, context: &mut TypeContext) {
    match relation {
        DeclarationRelation::Is(ty) => add_cast_type_expression_facts(ty, context),
        DeclarationRelation::Spec { target, .. } => add_cast_expression_facts(target, context),
        DeclarationRelation::InfixSpec { spec, target } => {
            for expression in infix_spec_arguments(spec) {
                add_cast_expression_facts(expression, context);
            }
            add_cast_expression_facts(target, context);
        }
    }
}

fn cast_expression_position(
    expression: &Expression,
    context: &TypeContext,
    locator: &mut SourceLocator<'_>,
) -> Option<SourcePosition> {
    match &expression.kind {
        ExpressionKind::Name(name) => locator.locate_symbol(name),
        ExpressionKind::Command(command) => {
            let active_command = active_command_expression(command, context);
            locator.locate_reference(&shape_for_command_expression(&active_command))
        }
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            cast_expression_position(expression, context, locator)
        }
        _ => None,
    }
}

fn check_type_expression(
    ty: &TypeExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match ty {
        TypeExpression::Builtin { .. } => {}
        // A bare name used as a type (`x is T`) is only valid when `T` is a known
        // type — i.e. a `T is \\type` fact is provable (e.g. a `when: T is \\type`
        // type parameter). Everything else (`\real`) parses as a Command.
        TypeExpression::Parameter { name, .. } => {
            let fact = TypeFact::Is {
                subject: name.clone(),
                ty: BUILTIN_TYPE_SIGNATURE.to_owned(),
                signature: BUILTIN_TYPE_SIGNATURE.to_owned(),
            };
            if !prove_fact(&fact, context, registry) {
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(name),
                    format!("`{name}` is not a known type"),
                );
            }
        }
        TypeExpression::Command(command) => {
            check_command_type_expression(command, context, path, locator, registry, event_log);
            let active_command = active_command_expression(command, context);
            for expression in command_expression_arguments(&active_command) {
                check_variadic_operand(expression, context, path, locator, registry, event_log);
            }
        }
        TypeExpression::RefinedCommand(command) => {
            check_refined_command_type_expression(
                command, context, path, locator, registry, event_log,
            );
            let active_command = active_refined_command_expression(command, context);
            for expression in refined_command_expression_arguments(&active_command) {
                check_variadic_operand(expression, context, path, locator, registry, event_log);
            }
        }
        TypeExpression::Tuple(tuple) => {
            for spec in &tuple.elements {
                check_function_type_spec(spec, context, path, locator, registry, event_log);
            }
        }
        TypeExpression::Set(set) => match &set.element {
            SetTypeElement::Spec(spec) => {
                check_function_type_spec(spec, context, path, locator, registry, event_log)
            }
            SetTypeElement::Tuple(tuple) => {
                for spec in &tuple.elements {
                    check_function_type_spec(spec, context, path, locator, registry, event_log);
                }
            }
        },
        TypeExpression::Function(function_type) => {
            for spec in function_type
                .inputs
                .iter()
                .chain(std::iter::once(&function_type.output))
            {
                check_function_type_spec(spec, context, path, locator, registry, event_log);
            }
        }
    }
}

fn check_set_predicate(
    predicate: &SetPredicate,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match predicate {
        SetPredicate::Expression(expression) => {
            check_expression(expression, context, path, locator, registry, event_log);
        }
        SetPredicate::Definition { target, value, .. } => {
            declare_set_target(target, context);
            check_expression(value, context, path, locator, registry, event_log);
            let target_key = key_for_set_target(target);
            register_symbol_binding_from_expression(&target_key, value, context);
            if expression_symbol_for_name(value).is_some() {
                context.add_fact(TypeFact::Is {
                    subject: target_key.clone(),
                    ty: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
                    signature: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
                });
            }
            if expression_is_symbolic_form_of(value) {
                context.add_fact(TypeFact::Is {
                    subject: target_key.clone(),
                    ty: BUILTIN_SYMBOLIC_FORM_SIGNATURE.to_owned(),
                    signature: BUILTIN_SYMBOLIC_FORM_SIGNATURE.to_owned(),
                });
            }
            let value_key = context.reduce_value_for_in_key(&key_for_expression(value));
            context.add_substitution(target_key, value_key);
        }
    }
}

fn check_builtin_type_predicate(
    subject: &Expression,
    ty: &TypeExpression,
    negated: bool,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let position = builtin_predicate_position(subject, context, locator);
    check_variadic_operand(subject, context, path, locator, registry, event_log);
    check_type_expression(ty, context, path, locator, registry, event_log);
    let Some(required) = fact_from_type_assertion_in_context(subject, ty, context) else {
        return;
    };
    let holds = prove_fact(&required, context, registry);
    if (!negated && holds) || (negated && !holds) {
        return;
    }

    let predicate = if negated { "is_not?" } else { "is?" };
    emit_error(
        event_log,
        path,
        position,
        format!(
            "Could not establish predicate `{} {predicate} {}`",
            key_for_expression(subject),
            key_for_type_expression_in_context(ty, context)
                .map(|(key, _)| key)
                .unwrap_or_else(|| key_for_non_command_type_expression(ty))
        ),
    );
}

fn builtin_predicate_position(
    subject: &Expression,
    context: &TypeContext,
    locator: &mut SourceLocator<'_>,
) -> Option<SourcePosition> {
    match &subject.kind {
        ExpressionKind::Command(command) => {
            let active_command = active_command_expression(command, context);
            locator.locate_reference(&shape_for_command_expression(&active_command))
        }
        ExpressionKind::Name(name) => locator.locate_symbol(name),
        _ => None,
    }
}

fn check_function_type_spec(
    spec: &FunctionTypeSpec,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if spec.subject != "_" {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&spec.subject),
            "Function type specs must use `_` as their subject",
        );
    }

    match &spec.kind {
        FunctionTypeSpecKind::Is(ty) => {
            check_type_expression(ty, context, path, locator, registry, event_log);
        }
        FunctionTypeSpecKind::Spec { target, .. } => {
            check_expression(target, context, path, locator, registry, event_log);
        }
    }
}

fn check_function_call_inputs(
    name: &str,
    arguments: &[Expression],
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let requirement_context = context_with_cast_expression_facts(arguments.iter(), context);
    let function_types = function_type_facts_for_subject(name, &requirement_context, registry);
    let mut matched_arity = false;
    for function_type in function_types {
        let TypeFact::FunctionType {
            inputs,
            output: _,
            variadic_input,
            ..
        } = function_type
        else {
            continue;
        };
        let argument_keys = arguments
            .iter()
            .map(|argument| effective_key_for_expression(argument, &requirement_context, registry))
            .collect::<Vec<_>>();
        let Some(input_checks) = function_type_input_checks_for_expressions(
            &inputs,
            variadic_input,
            arguments,
            &argument_keys,
        ) else {
            continue;
        };
        matched_arity = true;

        for (input, argument_subject) in input_checks {
            let required = instantiate_function_type_spec(input, &argument_subject);
            if !prove_fact(&required, &requirement_context, registry) {
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(name),
                    format!(
                        "Could not establish requirement `{}` for function `{name}`",
                        format_fact(&required)
                    ),
                );
            }
        }
    }

    if !matched_arity {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(name),
            format!(
                "Could not match function `{name}` with {} argument(s)",
                arguments.len()
            ),
        );
    }
}

fn has_function_call_disambiguation(
    name: &str,
    arity: usize,
    registry: &SignatureRegistry,
) -> bool {
    let key = DisambiguationKey::Function {
        name: name.to_owned(),
        arity,
    };
    has_disambiguation_for_key(&key, registry)
}

fn check_disambiguated_function_call(
    name: &str,
    arguments: &[Expression],
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let key = DisambiguationKey::Function {
        name: name.to_owned(),
        arity: arguments.len(),
    };
    if !registry
        .disambiguations
        .iter()
        .any(|rule| disambiguation_keys_match(&key, &rule.key))
    {
        return;
    }
    let requirement_context = context_with_cast_expression_facts(arguments.iter(), context);
    let actuals = arguments
        .iter()
        .map(|argument| effective_key_for_expression(argument, &requirement_context, registry))
        .collect::<Vec<_>>();
    let position = locator.locate_symbol(name);
    check_disambiguated_expression(
        &key,
        &actuals,
        &format!("function `{name}`"),
        position,
        &requirement_context,
        path,
        locator,
        registry,
        event_log,
    );
}

/// A plain named operator is syntactic sugar for application: `x |op| y` means
/// `op(x, y)` (and `f| x` / `x |f` mean `f(x)`). When the operator is a dotted
/// member path such as `M.*` or `x.y.z`, the application tracks down through the
/// value's fields as a member call on the value the path reaches; a bare name
/// becomes a plain function call.
fn desugar_named_operator_application(
    name: &str,
    span: Span,
    arguments: Vec<Expression>,
) -> Expression {
    match name.rsplit_once('.') {
        Some((owner_path, member)) => Expression::new(
            span,
            ExpressionKind::MemberCall {
                owner: Box::new(member_path_owner_expression(owner_path, span)),
                name: member.to_owned(),
                arguments,
            },
        ),
        None => Expression::new(
            span,
            ExpressionKind::FunctionCall {
                name: name.to_owned(),
                arguments,
            },
        ),
    }
}

/// Builds the owner expression for a dotted member path: `M` becomes a name and
/// `x.y` becomes `x` with `.y` accessed, so that the final segment can be called
/// on it.
fn member_path_owner_expression(path: &str, span: Span) -> Expression {
    let mut segments = path.split('.');
    let first = segments.next().unwrap_or_default();
    let mut owner = Expression::new(span, ExpressionKind::Name(first.to_owned()));
    for segment in segments {
        owner = Expression::new(
            span,
            ExpressionKind::MemberAccess {
                owner: Box::new(owner),
                name: segment.to_owned(),
            },
        );
    }
    owner
}

/// If `operator` is a plain named operator, returns the application it desugars
/// to (`x |op| y` == `op(x, y)`). Colon-qualified named operators and the
/// built-in symbolic operators are left to their own resolution paths.
fn binary_operator_application_desugaring(
    left: &Expression,
    operator: &BinaryOperator,
    right: &Expression,
    context: &TypeContext,
) -> Option<Expression> {
    let (symbol, kind, span, named) = match operator {
        BinaryOperator::Named(operator) => {
            (operator.name.clone(), operator.kind, operator.span, true)
        }
        BinaryOperator::Equality(operator)
        | BinaryOperator::Special(operator)
        | BinaryOperator::Add(operator)
        | BinaryOperator::Subtract(operator)
        | BinaryOperator::Multiply(operator)
        | BinaryOperator::Divide(operator)
        | BinaryOperator::Power(operator) => {
            (operator.text.clone(), operator.kind, operator.span, false)
        }
    };
    if kind != NamedOperatorKind::Plain {
        return None;
    }
    // A `|op|` named operator is always application sugar. A symbolic operator
    // (`*`, `+`, ...) is sugar for `symbol(x, y)` only when the symbol names a
    // bound value in scope (e.g. a magma's operation `*`); otherwise it keeps
    // its built-in arithmetic resolution.
    if !named && !context.has_name(&symbol) {
        return None;
    }
    Some(desugar_named_operator_application(
        &symbol,
        span,
        vec![left.clone(), right.clone()],
    ))
}

/// If `operator` is a named prefix operator, returns the application it desugars
/// to (`f| x` == `f(x)`). Arithmetic prefix operators such as `-x` keep their own
/// resolution path.
fn named_prefix_operator_desugaring(
    operator: &UnaryOperator,
    expression: &Expression,
) -> Option<Expression> {
    let UnaryOperator::Named(operator) = operator else {
        return None;
    };
    Some(desugar_named_operator_application(
        &operator.text,
        operator.span,
        vec![expression.clone()],
    ))
}

/// Every postfix expression operator is a named operator (`x |f`), so it is
/// always application sugar for `f(x)`.
fn postfix_operator_desugaring(expression: &Expression, operator: &Operator) -> Expression {
    desugar_named_operator_application(&operator.text, operator.span, vec![expression.clone()])
}

fn check_disambiguated_binary(
    left: &Expression,
    operator: &BinaryOperator,
    right: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some((key, label, symbol)) = disambiguation_key_for_binary_operator(operator) else {
        return;
    };
    if !has_disambiguation_for_key(&key, registry) {
        if context
            .active_disambiguations
            .iter()
            .any(|active| disambiguation_keys_match(active, &key))
        {
            return;
        }

        // No `Disambiguates` entry: fall back to a provided-symbol capability for
        // this operator owned by the operands' common type (e.g. `y * y` where
        // `y` is a magma element and `\magma.element` enables `x_ * y_`).
        if check_provided_binary_operator_by_operand_type(
            left, operator, right, context, path, locator, registry, event_log,
        ) {
            return;
        }

        emit_error(
            event_log,
            path,
            locator.locate_symbol(&symbol),
            format!("Could not resolve {label}: no matching `Disambiguates` entry was found"),
        );
        return;
    }
    let argument_expressions = [left, right];
    let requirement_context =
        context_with_cast_expression_facts(argument_expressions.iter().copied(), context);
    let requirement_context =
        context_with_expression_result_facts(left, &requirement_context, registry);
    let requirement_context =
        context_with_expression_result_facts(right, &requirement_context, registry);
    let actuals = argument_expressions
        .iter()
        .map(|expression| effective_key_for_expression(expression, &requirement_context, registry))
        .collect::<Vec<_>>();
    let position = locator.locate_symbol(&symbol);
    check_disambiguated_expression(
        &key,
        &actuals,
        &label,
        position,
        &requirement_context,
        path,
        locator,
        registry,
        event_log,
    );
}

fn check_disambiguated_prefix(
    operator: &UnaryOperator,
    expression: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let (key, label, symbol) = disambiguation_key_for_prefix_operator(operator);
    if !registry
        .disambiguations
        .iter()
        .any(|rule| disambiguation_keys_match(&key, &rule.key))
    {
        return;
    }
    let requirement_context =
        context_with_cast_expression_facts(std::iter::once(expression), context);
    let actuals = vec![effective_key_for_expression(
        expression,
        &requirement_context,
        registry,
    )];
    let position = locator.locate_symbol(&symbol);
    check_disambiguated_expression(
        &key,
        &actuals,
        &label,
        position,
        &requirement_context,
        path,
        locator,
        registry,
        event_log,
    );
}

fn check_provided_binary_operator(
    left: &Expression,
    operator: &BinaryOperator,
    right: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) -> bool {
    let (symbol, kind) = binary_operator_symbol_and_kind(operator);
    let Some(kind) = provided_binary_operator_kind(&symbol, kind) else {
        return false;
    };

    let key = DisambiguationKey::BinaryOperator(symbol.clone());
    let argument_expressions = [left, right];
    let requirement_context =
        context_with_cast_expression_facts(argument_expressions.iter().copied(), context);
    let requirement_context =
        context_with_expression_result_facts(left, &requirement_context, registry);
    let requirement_context =
        context_with_expression_result_facts(right, &requirement_context, registry);
    let actuals = argument_expressions
        .iter()
        .map(|expression| effective_key_for_expression(expression, &requirement_context, registry))
        .collect::<Vec<_>>();
    let Some(rule) =
        find_provided_symbol_rule(&key, kind, &actuals, &requirement_context, registry)
    else {
        if context.defer_unresolved_provided_symbols
            || binary_operator_uses_provided_by_default(operator)
        {
            return false;
        }

        emit_error(
            event_log,
            path,
            locator.locate_symbol(&symbol),
            format!(
                "Could not resolve operator `{symbol}` from {}",
                resolution_kind_label(kind)
            ),
        );
        return false;
    };

    let owner_actual = provided_symbol_owner_actual(kind, &actuals);
    check_provided_symbol_target(
        rule,
        &actuals,
        owner_actual.as_deref(),
        &requirement_context,
        path,
        locator,
        registry,
        event_log,
    );
    true
}

/// Resolves a plain binary operator through a provided-symbol capability owned by
/// the operands' common type — e.g. `y * y` where both operands are magma
/// elements and `\magma.element` enables `x_ * y_`. Both operands must have the
/// owner type (there is no colon to designate a single owner). Returns `false`
/// without emitting when no such capability applies, so the caller can report the
/// operator as unresolved.
fn check_provided_binary_operator_by_operand_type(
    left: &Expression,
    operator: &BinaryOperator,
    right: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) -> bool {
    let (symbol, _) = binary_operator_symbol_and_kind(operator);
    let key = DisambiguationKey::BinaryOperator(symbol);
    let argument_expressions = [left, right];
    let requirement_context =
        context_with_cast_expression_facts(argument_expressions.iter().copied(), context);
    let requirement_context =
        context_with_expression_result_facts(left, &requirement_context, registry);
    let requirement_context =
        context_with_expression_result_facts(right, &requirement_context, registry);
    let requirement_context = context_with_spec_reductions(&requirement_context, registry);
    let actuals = argument_expressions
        .iter()
        .map(|expression| effective_key_for_expression(expression, &requirement_context, registry))
        .collect::<Vec<_>>();
    let Some(rule) = find_provided_symbol_rule(
        &key,
        NamedOperatorKind::BothColon,
        &actuals,
        &requirement_context,
        registry,
    ) else {
        return false;
    };

    let owner_actual = provided_symbol_owner_actual(NamedOperatorKind::BothColon, &actuals);
    check_provided_symbol_target(
        rule,
        &actuals,
        owner_actual.as_deref(),
        &requirement_context,
        path,
        locator,
        registry,
        event_log,
    );
    true
}

fn check_provided_prefix_operator(
    operator: &UnaryOperator,
    expression: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let (key, _, _) = disambiguation_key_for_prefix_operator(operator);
    let requirement_context =
        context_with_cast_expression_facts(std::iter::once(expression), context);
    let actuals = vec![effective_key_for_expression(
        expression,
        &requirement_context,
        registry,
    )];
    let Some(rule) = find_provided_symbol_rule(
        &key,
        NamedOperatorKind::BothColon,
        &actuals,
        &requirement_context,
        registry,
    ) else {
        return;
    };

    let owner_actual = provided_symbol_owner_actual(NamedOperatorKind::LeftColon, &actuals);
    check_provided_symbol_target(
        rule,
        &actuals,
        owner_actual.as_deref(),
        &requirement_context,
        path,
        locator,
        registry,
        event_log,
    );
}

/// Top-level component names of a tuple key like `(X,*)` -> `["X", "*"]`, or
/// `None` when the key is not a parenthesized tuple.
fn tuple_key_components(key: &str) -> Option<Vec<String>> {
    let inner = key.strip_prefix('(')?.strip_suffix(')')?;
    if inner.trim().is_empty() {
        return Some(Vec::new());
    }
    let mut components = Vec::new();
    let mut depth = 0usize;
    let mut current = String::new();
    for ch in inner.chars() {
        match ch {
            '(' | '[' | '{' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            ',' if depth == 0 => {
                components.push(current.trim().to_owned());
                current.clear();
            }
            other => current.push(other),
        }
    }
    components.push(current.trim().to_owned());
    Some(components)
}

/// Resolves member access/call on a destructured tuple: when `owner` reduces to a
/// tuple key `(..., name, ...)` and `name` is a bound symbol, `owner.name` is the
/// component `name` itself and `owner.name(args)` is `name(args)`. This is what
/// lets `M.*` (and `x |M.*| y` == `M.*(x, y)`) reach the `*` component of a
/// destructured `M ::= (X, *)`.
/// The bare name of an owner expression, when it is a plain name (`M`).
fn owner_name_key(owner: &Expression) -> Option<String> {
    match &owner.kind {
        ExpressionKind::Name(name) => Some(name.clone()),
        _ => None,
    }
}

fn tuple_component_access_expression(
    owner: &Expression,
    name: &str,
    arguments: &[Expression],
    owner_actual: &str,
    context: &TypeContext,
) -> Option<Expression> {
    // `name` must be a component of the owner: either the owner reduces to a
    // tuple key `(..., name, ...)` (a tuple value), or the owner is a value
    // destructured as `M ::= (..., name, ...)` (recorded component names).
    let is_tuple_value_component = tuple_key_components(&context.normalize_key(owner_actual))
        .is_some_and(|components| components.iter().any(|component| component == name));
    let is_destructured_component = owner_name_key(owner)
        .and_then(|subject| context.destructured_components_of(&subject).cloned())
        .is_some_and(|components| components.iter().any(|component| component == name));
    if (!is_tuple_value_component && !is_destructured_component) || !context.has_name(name) {
        return None;
    }
    let kind = if arguments.is_empty() {
        ExpressionKind::Name(name.to_owned())
    } else {
        ExpressionKind::FunctionCall {
            name: name.to_owned(),
            arguments: arguments.to_vec(),
        }
    };
    Some(Expression::new(owner.span, kind))
}

/// Resolves `\object..field` against the destructuring target of a concrete
/// `Defines:`/`Realizes:` command. Unlike ordinary `value.field`, the component
/// does not need to be introduced into the caller's scope: its identity is
/// qualified by the command that owns it.
fn direct_component_access_expression(
    owner: &Expression,
    name: &str,
    arguments: &[Expression],
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<(Expression, TypeContext)> {
    let (signature, owner_key, actuals, arg_groups) = match &owner.kind {
        ExpressionKind::Grouped { expression, .. } => {
            return direct_component_access_expression(
                expression, name, arguments, context, registry,
            );
        }
        ExpressionKind::Command(command) => {
            let active = active_command_expression(command, context);
            let shape = shape_for_command_expression(&active);
            let signature = resolved_command_signature(&shape, registry);
            let actuals = command_expression_arguments(&active)
                .into_iter()
                .map(|argument| effective_key_for_expression(argument, context, registry))
                .collect::<Vec<_>>();
            (
                signature,
                key_for_command_expression(&active),
                actuals,
                Some(shape.arg_groups),
            )
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            let active = active_infix_command(command, context);
            let shape = shape_for_infix_command(&active);
            let mut arg_exprs = Vec::new();
            arg_exprs.push(left.as_ref());
            arg_exprs.extend(infix_command_arguments(&active));
            arg_exprs.push(right.as_ref());
            let actuals = arg_exprs
                .into_iter()
                .map(|argument| effective_key_for_expression(argument, context, registry))
                .collect::<Vec<_>>();
            (
                shape.signature,
                key_for_expression(owner),
                actuals,
                Some(shape.arg_groups),
            )
        }
        _ => return None,
    };
    if !signature_is_defined_value(&signature, registry) {
        return None;
    }
    let component_name = unstropped_name(name);
    let (resolved_sig, resolved_actuals, resolved_arg_groups) =
        if signature_has_kind(&signature, DefinitionKind::Equivalent, registry) {
            let (member_sig, member_actuals) =
                equivalent_defined_members(&signature, &actuals, context, registry)
                    .into_iter()
                    .find(|(member_sig, _)| {
                        registry.type_infos.get(member_sig).is_some_and(|info| {
                            info.component_types
                                .iter()
                                .any(|fact| unstropped_name(fact_subject(fact)) == component_name)
                        })
                    })?;
            (member_sig, member_actuals, None)
        } else {
            (signature, actuals, arg_groups)
        };
    let info = registry.type_infos.get(&resolved_sig)?;
    if !info
        .component_types
        .iter()
        .any(|fact| unstropped_name(fact_subject(fact)) == component_name)
    {
        return None;
    }

    let (mut substitutions, variadic_actuals) = command_parameter_substitutions(
        info,
        &resolved_actuals,
        resolved_arg_groups.as_deref(),
        context,
    );
    if let Some(owner_subject) = info.described.as_ref().or(info.defined_subject.as_ref()) {
        substitutions.insert(owner_subject.clone(), owner_key.clone());
    }
    for fact in &info.component_types {
        let component = fact_subject(fact);
        substitutions.insert(
            component.to_owned(),
            direct_component_key(&owner_key, component),
        );
    }

    let mut child = context.clone();
    for (left, right) in &info.substitutions {
        let left = substitute_key(left, &substitutions);
        let right = substitute_key(right, &substitutions);
        child.add_substitution(left.clone(), right.clone());
        if let Ok(expression) = crate::frontend::formulation::parse_expression(&right) {
            add_cast_expression_facts(&expression, &mut child);
            if let Some(literal) = coercion_expression_set_literal(&expression) {
                child.add_collection_literal(left, literal.clone());
            } else if let ExpressionKind::Set(literal) = expression.kind {
                child.add_collection_literal(left, literal);
            }
        }
    }
    for fact in &info.component_types {
        for instantiated in instantiate_variadic_fact(
            fact,
            &substitutions,
            &info.variadic_parameters,
            &variadic_actuals,
        ) {
            child.add_fact(child.normalize_fact(&instantiated));
        }
    }

    let component_key = direct_component_key(&owner_key, &component_name);
    child.declare_name(component_key.clone());
    let kind = if arguments.is_empty() {
        ExpressionKind::Name(component_key)
    } else {
        ExpressionKind::FunctionCall {
            name: component_key,
            arguments: arguments.to_vec(),
        }
    };
    Some((Expression::new(owner.span, kind), child))
}

fn direct_component_key(owner: &str, component: &str) -> String {
    format!("{owner}..{}", unstropped_name(component))
}

fn check_provided_member(
    owner: &Expression,
    name: &str,
    arguments: &[Expression],
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if matches!(owner.kind, ExpressionKind::Command(_)) {
        if let Some((component, child)) =
            direct_component_access_expression(owner, name, arguments, context, registry)
        {
            check_expression(&component, &child, path, locator, registry, event_log);
        } else {
            emit_error(
                event_log,
                path,
                locator.locate_symbol(name),
                format!(
                    "Could not resolve direct component `{name}`; `..` requires a component of a `Defines:` or `Realizes:` command"
                ),
            );
        }
        return;
    }

    let key = DisambiguationKey::Function {
        name: name.to_owned(),
        arity: arguments.len(),
    };
    let mut argument_expressions = Vec::new();
    argument_expressions.push(owner);
    argument_expressions.extend(arguments.iter());
    let requirement_context =
        context_with_cast_expression_facts(argument_expressions.iter().copied(), context);
    let requirement_context =
        context_with_expression_result_facts(owner, &requirement_context, registry);
    let requirement_context = context_with_spec_reductions(&requirement_context, registry);
    let owner_actual = effective_key_for_expression(owner, &requirement_context, registry);
    let actuals = arguments
        .iter()
        .map(|argument| effective_key_for_expression(argument, &requirement_context, registry))
        .collect::<Vec<_>>();
    let Some(rule) = find_member_provided_symbol_rule(
        &key,
        &owner_actual,
        &actuals,
        &requirement_context,
        registry,
    ) else {
        if let Some(expression) = tuple_component_access_expression(
            owner,
            name,
            arguments,
            &owner_actual,
            &requirement_context,
        ) {
            check_expression(
                &expression,
                &requirement_context,
                path,
                locator,
                registry,
                event_log,
            );
            return;
        }
        emit_error(
            event_log,
            path,
            locator.locate_symbol(name),
            format!(
                "Could not resolve member `{name}` for `{}`",
                context.normalize_key(&owner_actual)
            ),
        );
        return;
    };

    check_provided_symbol_target(
        rule,
        &actuals,
        Some(&owner_actual),
        &requirement_context,
        path,
        locator,
        registry,
        event_log,
    );
}

/// Materializes the output facts of a composite member owner. Provided-symbol
/// targets are checked in a child context that binds the owner's type
/// parameters and destructured components; retaining the target's output fact
/// lets a following member resolve on expressions such as `(x * y).inv`.
fn context_with_expression_result_facts(
    expression: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> TypeContext {
    let mut result = context.clone();
    let subject = effective_key_for_expression(expression, context, registry);
    let mut resolving = HashSet::new();
    let inferred = expression_result_facts(expression, &subject, context, registry, &mut resolving);
    for fact in inferred {
        result.add_fact(fact);
    }
    result
}

/// Materializes the inferred output facts for every expression in a command's
/// argument list.  Requirement substitution uses the expressions' effective
/// keys, so composite arguments (for example `z + z`) need their result facts
/// in the same context in which the instantiated requirements are proved.
fn context_with_expression_results<'a>(
    expressions: impl IntoIterator<Item = &'a Expression>,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> TypeContext {
    expressions
        .into_iter()
        .fold(context.clone(), |result, expression| {
            context_with_expression_result_facts(expression, &result, registry)
        })
}

fn expression_result_facts(
    expression: &Expression,
    result_subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Vec<TypeFact> {
    if let ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } =
        &expression.kind
    {
        return expression_result_facts(expression, result_subject, context, registry, resolving);
    }

    let resolving_key = format!("{}=>{result_subject}", key_for_expression(expression));
    if !resolving.insert(resolving_key.clone()) {
        return Vec::new();
    }

    let facts = match &expression.kind {
        ExpressionKind::FunctionCall { name, arguments } => {
            function_call_output_facts(name, arguments, result_subject, context, registry)
        }
        ExpressionKind::MemberCall {
            owner,
            name,
            arguments,
        } => member_output_facts(
            owner,
            name,
            arguments,
            result_subject,
            context,
            registry,
            resolving,
        ),
        ExpressionKind::MemberAccess { owner, name } => member_output_facts(
            owner,
            name,
            &[],
            result_subject,
            context,
            registry,
            resolving,
        ),
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => binary_operator_output_facts(
            left,
            operator,
            right,
            result_subject,
            context,
            registry,
            resolving,
        ),
        ExpressionKind::Command(command) => {
            let key = effective_key_for_expression(expression, context, registry);
            command_declared_result_facts(
                defined_output_facts_for_key(&key, context, registry),
                &command_expression_arguments(command),
                result_subject,
                context,
                registry,
            )
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            let key = effective_key_for_expression(expression, context, registry);
            let mut arguments = vec![left.as_ref()];
            arguments.extend(infix_command_arguments(command));
            arguments.push(right.as_ref());
            command_declared_result_facts(
                defined_output_facts_for_key(&key, context, registry),
                &arguments,
                result_subject,
                context,
                registry,
            )
        }
        ExpressionKind::BuiltinCommand(command) => {
            if extract_symbol_for_name(command).is_some() {
                vec![TypeFact::Is {
                    subject: result_subject.to_owned(),
                    ty: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
                    signature: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
                }]
            } else if extract_symbolic_form_arg(command).is_some() {
                vec![TypeFact::Is {
                    subject: result_subject.to_owned(),
                    ty: BUILTIN_SYMBOLIC_FORM_SIGNATURE.to_owned(),
                    signature: BUILTIN_SYMBOLIC_FORM_SIGNATURE.to_owned(),
                }]
            } else if let Some(arg) = extract_value_for_arg(command) {
                let target_name = match arg {
                    ValueForArg::SymbolFor(name) => Some(name),
                    ValueForArg::Name(sym) => context.resolve_symbol_target(&sym),
                };
                if let Some(target_name) = target_name {
                    let target_norm = context.normalize_key(&target_name);
                    let target_facts: Vec<TypeFact> = context
                        .facts
                        .iter()
                        .filter(|fact| {
                            let subj = fact_subject(fact);
                            subj == target_name
                                || subj == target_norm
                                || context.normalize_key(subj) == target_norm
                        })
                        .cloned()
                        .collect();
                    rebind_result_fact_subjects(target_facts, result_subject, context)
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        }
        ExpressionKind::SubsetCall(SubsetCall::One { target, .. } | SubsetCall::Two { target, .. }) => {
            variadic_element_result_facts(target, result_subject, context)
        }
        ExpressionKind::IndexedCall(call) => {
            variadic_element_result_facts(&call.target, result_subject, context)
        }
        ExpressionKind::VariadicSlice(slice) => {
            variadic_element_result_facts(&slice.name, result_subject, context)
        }
        _ => Vec::new(),
    };

    resolving.remove(&resolving_key);
    facts
}

/// Resolves the result of a command whose declaration gives the command itself a
/// callable type.  For example, natural addition may be declared as a binary
/// operation; applying it to two naturals yields the output spec inherited from
/// that operation's function type, rather than a value whose type is itself
/// `binary.operation`.
fn command_declared_result_facts(
    direct: Vec<TypeFact>,
    arguments: &[&Expression],
    result_subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let mut child = context.clone();
    for fact in &direct {
        child.add_fact(fact.clone());
    }

    let mut inferred = Vec::new();
    for fact in &direct {
        let subject = fact_subject(fact);
        for function_type in inferred_function_type_facts_for_subject(subject, &child, registry) {
            let TypeFact::FunctionType {
                inputs,
                output,
                variadic_input,
                ..
            } = function_type
            else {
                continue;
            };
            let argument_keys = arguments
                .iter()
                .map(|argument| effective_key_for_expression(argument, &child, registry))
                .collect::<Vec<_>>();
            let Some(input_checks) =
                function_type_input_checks(&inputs, variadic_input, &argument_keys)
            else {
                continue;
            };
            if input_checks.into_iter().all(|(input, argument)| {
                prove_fact(
                    &instantiate_function_type_spec(input, &argument),
                    &child,
                    registry,
                )
            }) {
                inferred.push(
                    child.normalize_fact(&instantiate_function_type_spec(&output, result_subject)),
                );
            }
        }
    }

    if inferred.is_empty() {
        rebind_result_fact_subjects(direct, result_subject, context)
    } else {
        inferred.sort_by_key(format_fact);
        inferred.dedup();
        inferred
    }
}

fn function_call_output_facts(
    name: &str,
    arguments: &[Expression],
    result_subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    inferred_function_type_facts_for_subject(name, context, registry)
        .into_iter()
        .filter_map(|fact| {
            let TypeFact::FunctionType {
                inputs,
                output,
                variadic_input,
                ..
            } = fact
            else {
                return None;
            };
            let argument_keys = arguments
                .iter()
                .map(|argument| effective_key_for_expression(argument, context, registry))
                .collect::<Vec<_>>();
            let input_checks = function_type_input_checks_for_expressions(
                &inputs,
                variadic_input,
                arguments,
                &argument_keys,
            )?;
            if variadic_input == FunctionVariadicInput::Separate
                && !input_checks.into_iter().all(|(input, argument)| {
                    prove_fact(
                        &instantiate_function_type_spec(input, &argument),
                        context,
                        registry,
                    )
                })
            {
                return None;
            }
            Some(context.normalize_fact(&instantiate_function_type_spec(&output, result_subject)))
        })
        .collect()
}

fn inferred_function_type_facts_for_subject(
    subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let subject = context.normalize_key(subject);
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for fact in &context.facts {
        collect_inferred_function_type_facts(
            fact,
            &subject,
            context,
            registry,
            &mut seen,
            &mut result,
        );
    }
    result
}

fn collect_inferred_function_type_facts(
    fact: &TypeFact,
    subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
    result: &mut Vec<TypeFact>,
) {
    let fact = context.normalize_fact(fact);
    if !seen.insert(fact.clone()) || context.normalize_key(fact_subject(&fact)) != subject {
        return;
    }
    if matches!(fact, TypeFact::FunctionType { .. }) {
        result.push(fact.clone());
    }
    for output in type_instance_output_facts(&fact, context, registry) {
        collect_inferred_function_type_facts(&output, subject, context, registry, seen, result);
    }
    for extended in reduce_extension_fact(&fact, context, registry) {
        collect_inferred_function_type_facts(&extended, subject, context, registry, seen, result);
    }
}

fn member_output_facts(
    owner: &Expression,
    name: &str,
    arguments: &[Expression],
    result_subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Vec<TypeFact> {
    if matches!(owner.kind, ExpressionKind::Command(_)) {
        let Some((component, child)) =
            direct_component_access_expression(owner, name, arguments, context, registry)
        else {
            return Vec::new();
        };
        if arguments.is_empty() {
            let component_subject = child.normalize_key(&key_for_expression(&component));
            return child
                .facts
                .iter()
                .filter(|fact| child.normalize_key(fact_subject(fact)) == component_subject)
                .cloned()
                .collect();
        }
        return expression_result_facts(&component, result_subject, &child, registry, resolving);
    }

    let reduced_context = context_with_spec_reductions(context, registry);
    let owner_actual = effective_key_for_expression(owner, &reduced_context, registry);
    let actuals = arguments
        .iter()
        .map(|argument| effective_key_for_expression(argument, &reduced_context, registry))
        .collect::<Vec<_>>();
    let key = DisambiguationKey::Function {
        name: name.to_owned(),
        arity: arguments.len(),
    };
    if let Some(rule) =
        find_member_provided_symbol_rule(&key, &owner_actual, &actuals, &reduced_context, registry)
    {
        return provided_symbol_output_facts(
            rule,
            &actuals,
            Some(&owner_actual),
            result_subject,
            &reduced_context,
            registry,
            resolving,
        );
    }
    let Some(component) =
        tuple_component_access_expression(owner, name, arguments, &owner_actual, &reduced_context)
    else {
        return Vec::new();
    };
    expression_result_facts(
        &component,
        result_subject,
        &reduced_context,
        registry,
        resolving,
    )
}

fn binary_operator_output_facts(
    left: &Expression,
    operator: &BinaryOperator,
    right: &Expression,
    result_subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Vec<TypeFact> {
    if let Some(call) = binary_operator_application_desugaring(left, operator, right, context) {
        let facts = expression_result_facts(&call, result_subject, context, registry, resolving);
        if !facts.is_empty() {
            return facts;
        }
    }

    let (symbol, kind) = binary_operator_symbol_and_kind(operator);
    let kind = provided_binary_operator_kind(&symbol, kind).unwrap_or(NamedOperatorKind::BothColon);
    let key = DisambiguationKey::BinaryOperator(symbol);
    let result_context = context_with_expression_result_facts(left, context, registry);
    let result_context = context_with_expression_result_facts(right, &result_context, registry);
    let reduced_context = context_with_spec_reductions(&result_context, registry);
    let actuals = [left, right]
        .iter()
        .map(|expression| effective_key_for_expression(expression, &reduced_context, registry))
        .collect::<Vec<_>>();
    let Some(rule) = find_provided_symbol_rule(&key, kind, &actuals, &reduced_context, registry)
    else {
        return Vec::new();
    };
    let owner_actual = provided_symbol_owner_actual(kind, &actuals);
    provided_symbol_output_facts(
        rule,
        &actuals,
        owner_actual.as_deref(),
        result_subject,
        &reduced_context,
        registry,
        resolving,
    )
}

fn provided_symbol_output_facts(
    rule: &ProvidedSymbolRule,
    actuals: &[String],
    owner_actual: Option<&str>,
    result_subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Vec<TypeFact> {
    let mut child = context.clone();
    let mut directional_substitutions = HashMap::new();
    for parameter in &rule.parameters {
        child.declare_name(parameter.clone());
    }
    for (parameter, actual) in rule.parameters.iter().zip(actuals) {
        let actual = context.normalize_key(actual);
        child.add_substitution(parameter.clone(), actual.clone());
        directional_substitutions.insert(parameter.clone(), actual);
    }
    if let Some(owner_actual) = owner_actual {
        let owner_actual = context.normalize_key(owner_actual);
        bind_provided_symbol_owner_type_parameters(
            rule,
            &owner_actual,
            context,
            &mut child,
            registry,
        );
        child.declare_name(rule.owner_subject.clone());
        child.add_substitution(rule.owner_subject.clone(), owner_actual.clone());
        directional_substitutions.insert(rule.owner_subject.clone(), owner_actual.clone());
        if let Some(source_subject) = &rule.source_subject {
            child.declare_name(source_subject.clone());
            child.add_substitution(source_subject.clone(), owner_actual.clone());
            directional_substitutions.insert(source_subject.clone(), owner_actual);
        }
    }
    bind_owner_parameter_destructurings(rule, &mut child, registry);
    expression_result_facts(&rule.target, result_subject, &child, registry, resolving)
        .into_iter()
        .map(|fact| substitute_fact(&fact, &directional_substitutions))
        .collect()
}

fn rebind_result_fact_subjects(
    facts: Vec<TypeFact>,
    result_subject: &str,
    context: &TypeContext,
) -> Vec<TypeFact> {
    facts
        .into_iter()
        .map(|fact| {
            let substitutions =
                HashMap::from([(fact_subject(&fact).to_owned(), result_subject.to_owned())]);
            context.normalize_fact(&substitute_fact(&fact, &substitutions))
        })
        .collect()
}

fn check_provided_callable_owner_function(
    name: &str,
    arguments: &[Expression],
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) -> bool {
    let requirement_context = context_with_cast_expression_facts(arguments.iter(), context);
    let actuals = arguments
        .iter()
        .map(|argument| effective_key_for_expression(argument, &requirement_context, registry))
        .collect::<Vec<_>>();
    let Some(rule) = find_callable_owner_provided_symbol_rule(
        name,
        arguments.len(),
        &actuals,
        &requirement_context,
        registry,
    ) else {
        return false;
    };

    check_provided_symbol_target(
        rule,
        &actuals,
        Some(name),
        &requirement_context,
        path,
        locator,
        registry,
        event_log,
    );
    true
}

fn provided_symbol_owner_actual(kind: NamedOperatorKind, actuals: &[String]) -> Option<String> {
    match kind {
        NamedOperatorKind::Plain => None,
        NamedOperatorKind::LeftColon | NamedOperatorKind::BothColon => actuals.first().cloned(),
        NamedOperatorKind::RightColon => actuals.last().cloned(),
    }
}

fn find_provided_symbol_rule<'a>(
    key: &DisambiguationKey,
    kind: NamedOperatorKind,
    actuals: &[String],
    context: &TypeContext,
    registry: &'a SignatureRegistry,
) -> Option<&'a ProvidedSymbolRule> {
    registry.provided_symbols.iter().find(|rule| {
        let owner_actual = provided_symbol_owner_actual(kind, actuals);
        disambiguation_keys_match(key, &rule.key)
            && rule.parameters.len() == actuals.len()
            && provided_symbol_owner_matches(
                kind,
                &rule.owner_signature,
                actuals,
                context,
                registry,
            )
            && provided_symbol_source_matches(rule, owner_actual.as_deref(), context)
    })
}

fn find_member_provided_symbol_rule<'a>(
    key: &DisambiguationKey,
    owner_actual: &str,
    actuals: &[String],
    context: &TypeContext,
    registry: &'a SignatureRegistry,
) -> Option<&'a ProvidedSymbolRule> {
    registry.provided_symbols.iter().find(|rule| {
        disambiguation_keys_match(key, &rule.key)
            && rule.parameters.len() == actuals.len()
            && has_type_signature(owner_actual, &rule.owner_signature, context, registry)
            && provided_symbol_source_matches(rule, Some(owner_actual), context)
    })
}

fn find_callable_owner_provided_symbol_rule<'a>(
    owner_actual: &str,
    arity: usize,
    actuals: &[String],
    context: &TypeContext,
    registry: &'a SignatureRegistry,
) -> Option<&'a ProvidedSymbolRule> {
    registry.provided_symbols.iter().find(|rule| {
        matches!(
            &rule.key,
            DisambiguationKey::Function { name, arity: key_arity }
                if name == &rule.owner_subject && *key_arity == arity
        ) && rule.parameters.len() == actuals.len()
            && has_type_signature(owner_actual, &rule.owner_signature, context, registry)
            && provided_symbol_source_matches(rule, Some(owner_actual), context)
    })
}

fn provided_symbol_source_matches(
    rule: &ProvidedSymbolRule,
    owner_actual: Option<&str>,
    context: &TypeContext,
) -> bool {
    rule.source_subject.is_none()
        || owner_actual.is_some_and(|actual| context.collection_literal(actual).is_some())
}

fn provided_symbol_owner_matches(
    kind: NamedOperatorKind,
    owner_signature: &str,
    actuals: &[String],
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    match kind {
        NamedOperatorKind::Plain => false,
        NamedOperatorKind::LeftColon => actuals
            .first()
            .is_some_and(|actual| has_type_signature(actual, owner_signature, context, registry)),
        NamedOperatorKind::RightColon => actuals
            .last()
            .is_some_and(|actual| has_type_signature(actual, owner_signature, context, registry)),
        NamedOperatorKind::BothColon => actuals
            .iter()
            .all(|actual| has_type_signature(actual, owner_signature, context, registry)),
    }
}

fn check_provided_symbol_target(
    rule: &ProvidedSymbolRule,
    actuals: &[String],
    owner_actual: Option<&str>,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut child = context.clone();
    for parameter in &rule.parameters {
        child.declare_name(parameter.clone());
    }
    for (parameter, actual) in rule.parameters.iter().zip(actuals) {
        child.add_substitution(parameter.clone(), context.normalize_key(actual));
    }
    if let Some(owner_actual) = owner_actual {
        bind_provided_symbol_owner_type_parameters(
            rule,
            owner_actual,
            context,
            &mut child,
            registry,
        );
        child.declare_name(rule.owner_subject.clone());
        child.add_substitution(
            rule.owner_subject.clone(),
            context.normalize_key(owner_actual),
        );
        if let Some(source_subject) = &rule.source_subject {
            child.declare_name(source_subject.clone());
            child.add_substitution(source_subject.clone(), context.normalize_key(owner_actual));
        }
    }
    bind_owner_parameter_destructurings(rule, &mut child, registry);
    check_expression(&rule.target, &child, path, locator, registry, event_log);
}

/// Makes the owner type's destructuring parameters (`M ::= (X, *)` in
/// `\magma.element:of{M ::= (X, *)}`) available while a provided-symbol rule's
/// target is checked, so a target that reaches those components (`x_ |M.*| y_`)
/// resolves `M.*` to the operation component.
fn bind_owner_parameter_destructurings(
    rule: &ProvidedSymbolRule,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    let Some(info) = registry.type_infos.get(&rule.owner_signature) else {
        return;
    };
    for parameter in info.parameter_destructurings.clone() {
        bind_destructured_parameter(&parameter, context, registry);
    }
}

/// Instantiates the parameters of the type that owns a provided symbol. For a
/// member declared on `\element:of{C}`, using that member on `p is
/// \element:of{D}` must substitute `C := D` throughout the capability target.
fn bind_provided_symbol_owner_type_parameters(
    rule: &ProvidedSymbolRule,
    owner_actual: &str,
    source: &TypeContext,
    target: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    let Some(info) = registry.type_infos.get(&rule.owner_signature) else {
        return;
    };
    let Some(actuals) =
        type_actuals_for_signature(owner_actual, &rule.owner_signature, source, registry)
    else {
        return;
    };
    for (parameter, actual) in info.parameters.iter().zip(actuals) {
        target.declare_name(parameter.clone());
        target.add_substitution(parameter.clone(), source.normalize_key(&actual));
    }
}

fn effective_key_for_expression(
    expression: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> String {
    let mut resolving = HashSet::new();
    effective_key_for_expression_inner(expression, context, registry, &mut resolving)
}

fn effective_key_for_expression_inner(
    expression: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> String {
    if let ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } =
        &expression.kind
    {
        return effective_key_for_expression_inner(expression, context, registry, resolving);
    }

    let raw_key = context.normalize_key(&key_for_expression(expression));
    if !resolving.insert(raw_key.clone()) {
        return raw_key;
    }

    let result = match &expression.kind {
        ExpressionKind::FunctionCall { name, arguments } => {
            effective_key_for_function_call(name, arguments, context, registry, resolving)
        }
        ExpressionKind::MemberCall {
            owner,
            name,
            arguments,
        } => effective_key_for_member_call(owner, name, arguments, context, registry, resolving),
        ExpressionKind::MemberAccess { owner, name } => {
            effective_key_for_member_access(owner, name, context, registry, resolving)
        }
        ExpressionKind::Prefix {
            operator,
            expression,
        } => {
            effective_key_for_prefix_expression(operator, expression, context, registry, resolving)
        }
        ExpressionKind::Postfix {
            expression,
            operator,
        } => {
            effective_key_for_postfix_expression(expression, operator, context, registry, resolving)
        }
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => {
            effective_key_for_binary_expression(left, operator, right, context, registry, resolving)
        }
        ExpressionKind::Coercion {
            value: expression, ..
        } => Some(effective_key_for_expression_inner(
            expression, context, registry, resolving,
        )),
        ExpressionKind::BuiltinCommand(command) => {
            if let Some(arg) = extract_value_for_arg(command) {
                match arg {
                    ValueForArg::SymbolFor(name) => Some(context.normalize_key(&name)),
                    ValueForArg::Name(sym) => context
                        .resolve_symbol_target(&sym)
                        .map(|target| context.normalize_key(&target)),
                }
            } else {
                None
            }
        }
        _ => None,
    }
    .unwrap_or_else(|| raw_key.clone());

    resolving.remove(&raw_key);
    result
}

fn effective_keys_for_expressions(
    expressions: &[Expression],
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Vec<String> {
    expressions
        .iter()
        .map(|expression| {
            effective_key_for_expression_inner(expression, context, registry, resolving)
        })
        .collect()
}

fn effective_key_for_function_call(
    name: &str,
    arguments: &[Expression],
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Option<String> {
    let key = DisambiguationKey::Function {
        name: name.to_owned(),
        arity: arguments.len(),
    };
    let actuals = effective_keys_for_expressions(arguments, context, registry, resolving);
    if let Some(rule) =
        find_callable_owner_provided_symbol_rule(name, arguments.len(), &actuals, context, registry)
    {
        return Some(effective_key_for_provided_symbol_target(
            rule,
            &actuals,
            Some(name),
            context,
            registry,
            resolving,
        ));
    }
    effective_key_for_disambiguated_target(&key, &actuals, context, registry, resolving)
}

fn effective_key_for_member_call(
    owner: &Expression,
    name: &str,
    arguments: &[Expression],
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Option<String> {
    if matches!(owner.kind, ExpressionKind::Command(_)) {
        let (component, child) =
            direct_component_access_expression(owner, name, arguments, context, registry)?;
        return Some(effective_key_for_expression_inner(
            &component, &child, registry, resolving,
        ));
    }

    let reduced_context = context_with_spec_reductions(context, registry);
    let key = DisambiguationKey::Function {
        name: name.to_owned(),
        arity: arguments.len(),
    };
    let owner_actual =
        effective_key_for_expression_inner(owner, &reduced_context, registry, resolving);
    let actuals = effective_keys_for_expressions(arguments, &reduced_context, registry, resolving);
    if let Some(rule) =
        find_member_provided_symbol_rule(&key, &owner_actual, &actuals, &reduced_context, registry)
    {
        return Some(effective_key_for_provided_symbol_target(
            rule,
            &actuals,
            Some(&owner_actual),
            &reduced_context,
            registry,
            resolving,
        ));
    }
    if let Some(expression) =
        tuple_component_access_expression(owner, name, arguments, &owner_actual, &reduced_context)
    {
        return Some(effective_key_for_expression_inner(
            &expression,
            &reduced_context,
            registry,
            resolving,
        ));
    }
    None
}

fn effective_key_for_member_access(
    owner: &Expression,
    name: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Option<String> {
    effective_key_for_member_call(owner, name, &[], context, registry, resolving)
}

fn effective_key_for_prefix_expression(
    operator: &UnaryOperator,
    expression: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Option<String> {
    if let Some(call) = named_prefix_operator_desugaring(operator, expression) {
        return Some(effective_key_for_expression_inner(
            &call, context, registry, resolving,
        ));
    }

    let (key, _, _) = disambiguation_key_for_prefix_operator(operator);
    let actuals = vec![effective_key_for_expression_inner(
        expression, context, registry, resolving,
    )];
    if let Some(key) =
        effective_key_for_disambiguated_target(&key, &actuals, context, registry, resolving)
    {
        return Some(key);
    }

    let rule = find_provided_symbol_rule(
        &key,
        NamedOperatorKind::BothColon,
        &actuals,
        context,
        registry,
    )?;
    let owner_actual = provided_symbol_owner_actual(NamedOperatorKind::LeftColon, &actuals);
    Some(effective_key_for_provided_symbol_target(
        rule,
        &actuals,
        owner_actual.as_deref(),
        context,
        registry,
        resolving,
    ))
}

fn effective_key_for_postfix_expression(
    expression: &Expression,
    operator: &Operator,
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Option<String> {
    let call = postfix_operator_desugaring(expression, operator);
    Some(effective_key_for_expression_inner(
        &call, context, registry, resolving,
    ))
}

fn effective_key_for_binary_expression(
    left: &Expression,
    operator: &BinaryOperator,
    right: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Option<String> {
    if let Some(call) = binary_operator_application_desugaring(left, operator, right, context) {
        return Some(effective_key_for_expression_inner(
            &call, context, registry, resolving,
        ));
    }

    let (symbol, kind) = binary_operator_symbol_and_kind(operator);
    let actuals = vec![
        effective_key_for_expression_inner(left, context, registry, resolving),
        effective_key_for_expression_inner(right, context, registry, resolving),
    ];

    if let Some(kind) = provided_binary_operator_kind(&symbol, kind) {
        if let Some(rule) = find_provided_symbol_rule(
            &DisambiguationKey::BinaryOperator(symbol.clone()),
            kind,
            &actuals,
            context,
            registry,
        ) {
            let owner_actual = provided_symbol_owner_actual(kind, &actuals);
            return Some(effective_key_for_provided_symbol_target(
                rule,
                &actuals,
                owner_actual.as_deref(),
                context,
                registry,
                resolving,
            ));
        }
    }

    if binary_operator_uses_provided_by_default(operator) {
        return None;
    }

    let (key, _, _) = disambiguation_key_for_binary_operator(operator)?;
    if let Some(result) =
        effective_key_for_disambiguated_target(&key, &actuals, context, registry, resolving)
    {
        return Some(result);
    }

    // Fall back to a provided-symbol capability owned by the operands' common
    // type (mirrors `check_provided_binary_operator_by_operand_type`), so
    // `y * y` yields its result type when `\magma.element` enables `x_ * y_`.
    let operand_key = DisambiguationKey::BinaryOperator(symbol);
    let reduced_context = context_with_spec_reductions(context, registry);
    let rule = find_provided_symbol_rule(
        &operand_key,
        NamedOperatorKind::BothColon,
        &actuals,
        &reduced_context,
        registry,
    )?;
    let owner_actual = provided_symbol_owner_actual(NamedOperatorKind::BothColon, &actuals);
    Some(effective_key_for_provided_symbol_target(
        rule,
        &actuals,
        owner_actual.as_deref(),
        &reduced_context,
        registry,
        resolving,
    ))
}

fn effective_key_for_disambiguated_target(
    key: &DisambiguationKey,
    actuals: &[String],
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Option<String> {
    let rule = registry
        .disambiguations
        .iter()
        .find(|rule| disambiguation_keys_match(key, &rule.key))?;
    if rule.parameters.len() != actuals.len()
        || context
            .active_disambiguations
            .iter()
            .any(|active| disambiguation_keys_match(active, &rule.key))
    {
        return None;
    }

    for branch in &rule.branches {
        if disambiguation_branch_matches(rule, branch, actuals, context, registry) {
            return effective_key_for_disambiguation_target(
                rule,
                branch.substitutions.as_slice(),
                actuals,
                &branch.to,
                context,
                registry,
                resolving,
            );
        }
    }

    let expression = rule.else_expression.as_ref()?;
    effective_key_for_disambiguation_target(
        rule,
        &[],
        actuals,
        expression,
        context,
        registry,
        resolving,
    )
}

fn effective_key_for_disambiguation_target(
    rule: &DisambiguationRule,
    branch_substitutions: &[(String, String)],
    actuals: &[String],
    expression: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> Option<String> {
    let mut child = context.activate_disambiguation(&rule.key)?;
    let substitutions = disambiguation_substitutions(rule, actuals, context);
    for parameter in &rule.parameters {
        child.declare_name(parameter.clone());
    }
    for (parameter, actual) in rule.parameters.iter().zip(actuals) {
        child.add_substitution(parameter.clone(), context.normalize_key(actual));
    }
    for (left, right) in branch_substitutions {
        child.add_substitution(
            substitute_key(left, &substitutions),
            substitute_key(right, &substitutions),
        );
    }

    Some(effective_key_for_expression_inner(
        expression, &child, registry, resolving,
    ))
}

fn effective_key_for_provided_symbol_target(
    rule: &ProvidedSymbolRule,
    actuals: &[String],
    owner_actual: Option<&str>,
    context: &TypeContext,
    registry: &SignatureRegistry,
    resolving: &mut HashSet<String>,
) -> String {
    let mut child = context.clone();
    let mut directional_substitutions = HashMap::new();
    for parameter in &rule.parameters {
        child.declare_name(parameter.clone());
    }
    for (parameter, actual) in rule.parameters.iter().zip(actuals) {
        let actual = context.normalize_key(actual);
        child.add_substitution(parameter.clone(), actual.clone());
        directional_substitutions.insert(parameter.clone(), actual);
    }
    if let Some(owner_actual) = owner_actual {
        let owner_actual = context.normalize_key(owner_actual);
        bind_provided_symbol_owner_type_parameters(
            rule,
            &owner_actual,
            context,
            &mut child,
            registry,
        );
        child.declare_name(rule.owner_subject.clone());
        child.add_substitution(rule.owner_subject.clone(), owner_actual.clone());
        directional_substitutions.insert(rule.owner_subject.clone(), owner_actual.clone());
        if let Some(source_subject) = &rule.source_subject {
            child.declare_name(source_subject.clone());
            child.add_substitution(source_subject.clone(), owner_actual.clone());
            directional_substitutions.insert(source_subject.clone(), owner_actual);
        }
    }
    bind_owner_parameter_destructurings(rule, &mut child, registry);

    // TypeContext substitutions represent equivalence classes and normalize to
    // the lexicographically smallest representative.  That is useful for fact
    // comparison, but a capability target must retain the call-site operands:
    // `x_ + y_ :=> x_ \.plus./ y_` applied to `z + z` must yield
    // `z \.plus./ z`, not the formal `x_ \.plus./ y_`.  Reapply the bindings
    // directionally before the effective key escapes this child context.
    substitute_key(
        &effective_key_for_expression_inner(&rule.target, &child, registry, resolving),
        &directional_substitutions,
    )
}

fn binary_operator_symbol_and_kind(operator: &BinaryOperator) -> (String, NamedOperatorKind) {
    match operator {
        BinaryOperator::Equality(operator)
        | BinaryOperator::Special(operator)
        | BinaryOperator::Add(operator)
        | BinaryOperator::Subtract(operator)
        | BinaryOperator::Multiply(operator)
        | BinaryOperator::Divide(operator)
        | BinaryOperator::Power(operator) => (operator.text.clone(), operator.kind),
        BinaryOperator::Named(operator) => (operator.name.clone(), operator.kind),
    }
}

fn provided_binary_operator_kind(
    symbol: &str,
    kind: NamedOperatorKind,
) -> Option<NamedOperatorKind> {
    match (symbol, kind) {
        ("=", NamedOperatorKind::Plain) => Some(NamedOperatorKind::BothColon),
        ("!=", NamedOperatorKind::Plain) => Some(NamedOperatorKind::BothColon),
        (_, NamedOperatorKind::Plain) => None,
        (_, kind) => Some(kind),
    }
}

fn binary_operator_uses_provided_by_default(operator: &BinaryOperator) -> bool {
    let (symbol, kind) = binary_operator_symbol_and_kind(operator);
    matches!(symbol.as_str(), "=" | "!=") && kind == NamedOperatorKind::Plain
}

fn resolution_kind_label(kind: NamedOperatorKind) -> &'static str {
    match kind {
        NamedOperatorKind::Plain => "the local or global scope",
        NamedOperatorKind::LeftColon => "the left operand type",
        NamedOperatorKind::RightColon => "the right operand type",
        NamedOperatorKind::BothColon => "the common operand type",
    }
}

fn check_disambiguated_expression(
    key: &DisambiguationKey,
    actuals: &[String],
    label: &str,
    position: Option<SourcePosition>,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(rule) = registry
        .disambiguations
        .iter()
        .find(|rule| disambiguation_keys_match(key, &rule.key))
    else {
        return;
    };
    if rule.parameters.len() != actuals.len() {
        return;
    }
    if context
        .active_disambiguations
        .iter()
        .any(|active| disambiguation_keys_match(active, &rule.key))
    {
        return;
    }

    for branch in &rule.branches {
        if disambiguation_branch_matches(rule, branch, actuals, context, registry) {
            check_disambiguation_target(
                rule,
                branch.substitutions.as_slice(),
                actuals,
                &branch.to,
                context,
                path,
                locator,
                registry,
                event_log,
            );
            return;
        }
    }

    if let Some(expression) = &rule.else_expression {
        check_disambiguation_target(
            rule,
            &[],
            actuals,
            expression,
            context,
            path,
            locator,
            registry,
            event_log,
        );
        return;
    }

    emit_error(
        event_log,
        path,
        position,
        format!(
            "Could not disambiguate {label} for arguments `{}`",
            actuals.join("`, `")
        ),
    );
}

fn check_disambiguation_target(
    rule: &DisambiguationRule,
    branch_substitutions: &[(String, String)],
    actuals: &[String],
    expression: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(mut child) = context.activate_disambiguation(&rule.key) else {
        return;
    };
    let substitutions = disambiguation_substitutions(rule, actuals, context);
    for parameter in &rule.parameters {
        child.declare_name(parameter.clone());
    }
    for (parameter, actual) in rule.parameters.iter().zip(actuals) {
        child.add_substitution(parameter.clone(), context.normalize_key(actual));
    }
    for (left, right) in branch_substitutions {
        child.add_substitution(
            substitute_key(left, &substitutions),
            substitute_key(right, &substitutions),
        );
    }
    check_expression(expression, &child, path, locator, registry, event_log);
}

fn disambiguation_branch_matches(
    rule: &DisambiguationRule,
    branch: &DisambiguationBranch,
    actuals: &[String],
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    let substitutions = disambiguation_substitutions(rule, actuals, context);
    let mut requirement_context = context.clone();
    for (left, right) in &branch.substitutions {
        requirement_context.add_substitution(
            substitute_key(left, &substitutions),
            substitute_key(right, &substitutions),
        );
    }

    branch.requirements.iter().all(|requirement| {
        let instantiated = substitute_fact(requirement, &substitutions);
        prove_fact_without_viewable(&instantiated, &requirement_context, registry)
    })
}

fn disambiguation_substitutions(
    rule: &DisambiguationRule,
    actuals: &[String],
    context: &TypeContext,
) -> HashMap<String, String> {
    rule.parameters
        .iter()
        .zip(actuals)
        .map(|(parameter, actual)| (parameter.clone(), context.normalize_key(actual)))
        .collect()
}

fn disambiguation_keys_match(left: &DisambiguationKey, right: &DisambiguationKey) -> bool {
    left == right
        || equivalent_disambiguation_keys(left)
            .iter()
            .any(|key| key == right)
}

fn has_disambiguation_for_key(key: &DisambiguationKey, registry: &SignatureRegistry) -> bool {
    registry
        .disambiguations
        .iter()
        .any(|rule| disambiguation_keys_match(key, &rule.key))
}

fn equivalent_disambiguation_keys(key: &DisambiguationKey) -> Vec<DisambiguationKey> {
    match key {
        DisambiguationKey::BinaryOperator(operator) => vec![DisambiguationKey::Function {
            name: function_name_for_operator(operator),
            arity: 2,
        }],
        DisambiguationKey::Function { name, arity: 2 } => {
            vec![DisambiguationKey::BinaryOperator(function_operator_name(
                name,
            ))]
        }
        DisambiguationKey::PrefixOperator(operator)
        | DisambiguationKey::PostfixOperator(operator) => vec![DisambiguationKey::Function {
            name: function_name_for_operator(operator),
            arity: 1,
        }],
        DisambiguationKey::Function { name, arity: 1 } => vec![
            DisambiguationKey::PrefixOperator(function_operator_name(name)),
            DisambiguationKey::PostfixOperator(function_operator_name(name)),
        ],
        DisambiguationKey::Function { .. } => Vec::new(),
    }
}

fn function_name_for_operator(operator: &str) -> String {
    if is_plain_function_name(operator) {
        operator.to_owned()
    } else {
        format!("`{operator}`")
    }
}

fn function_operator_name(name: &str) -> String {
    unstrop_operator_name(name).unwrap_or_else(|| name.to_owned())
}

fn unstrop_operator_name(name: &str) -> Option<String> {
    name.strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
        .map(ToOwned::to_owned)
}

/// The symbol a name resolves to. A backtick-stropped operator (`` `*` ``) is
/// just the operator (`*`) referred to by name, so stropping is removed for
/// symbol lookup, keying, and type resolution.
fn unstropped_name(name: &str) -> String {
    unstrop_operator_name(name).unwrap_or_else(|| name.to_owned())
}

fn is_plain_function_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn disambiguation_key_for_binary_operator(
    operator: &BinaryOperator,
) -> Option<(DisambiguationKey, String, String)> {
    match operator {
        BinaryOperator::Special(operator)
        | BinaryOperator::Add(operator)
        | BinaryOperator::Subtract(operator)
        | BinaryOperator::Multiply(operator)
        | BinaryOperator::Divide(operator)
        | BinaryOperator::Power(operator)
            if operator.kind == NamedOperatorKind::Plain =>
        {
            Some((
                DisambiguationKey::BinaryOperator(operator.text.clone()),
                format!("operator `{}`", operator.text),
                operator.text.clone(),
            ))
        }
        BinaryOperator::Equality(_)
        | BinaryOperator::Special(_)
        | BinaryOperator::Add(_)
        | BinaryOperator::Subtract(_)
        | BinaryOperator::Multiply(_)
        | BinaryOperator::Divide(_)
        | BinaryOperator::Power(_) => None,
        BinaryOperator::Named(operator) if operator.kind == NamedOperatorKind::Plain => Some((
            DisambiguationKey::BinaryOperator(operator.name.clone()),
            format!("operator `|{}|`", operator.name),
            operator.name.clone(),
        )),
        BinaryOperator::Named(_) => None,
    }
}

fn disambiguation_key_for_prefix_operator(
    operator: &UnaryOperator,
) -> (DisambiguationKey, String, String) {
    match operator {
        UnaryOperator::Arithmetic(operator) => (
            DisambiguationKey::PrefixOperator(operator.text.clone()),
            format!("operator `{}`", operator.text),
            operator.text.clone(),
        ),
        UnaryOperator::Named(operator) => (
            DisambiguationKey::PrefixOperator(operator.text.clone()),
            format!("operator `{}|`", operator.text),
            operator.text.clone(),
        ),
    }
}

fn check_function_call_result(
    subject: &Expression,
    ty: &TypeExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let ExpressionKind::FunctionCall { name, .. } = &subject.kind else {
        return;
    };
    let Some(required) = fact_from_type_assertion(subject, ty) else {
        return;
    };
    check_function_call_result_fact(
        name, subject, required, context, path, locator, registry, event_log,
    );
}

fn check_function_call_spec_result(
    statement: &SpecStatement,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let ExpressionKind::FunctionCall { name, .. } = &statement.subject.kind else {
        return;
    };
    let required = TypeFact::Spec {
        subject: key_for_expression(&statement.subject),
        operator: statement.operator.clone(),
        target: statement.name.clone(),
    };
    check_function_call_result_fact(
        name,
        &statement.subject,
        required,
        context,
        path,
        locator,
        registry,
        event_log,
    );
}

fn check_function_call_result_fact(
    name: &str,
    subject: &Expression,
    required: TypeFact,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let requirement_context = context_with_cast_expression_facts(std::iter::once(subject), context);
    let function_types = function_type_facts_for_subject(name, &requirement_context, registry);
    let mut found_matching_arity = false;
    for function_type in &function_types {
        if function_type_matches_call_arity(function_type, function_call_arity(subject)) {
            found_matching_arity = true;
        }
        let mut seen = HashSet::new();
        if function_type_implies_required(
            function_type,
            &required,
            &requirement_context,
            registry,
            &mut seen,
            true,
        ) {
            return;
        }
    }

    if found_matching_arity {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(name),
            format!(
                "Could not establish function call result `{}`",
                format_fact(&required)
            ),
        );
    }
}

fn check_command_expression(
    command: &CommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    check_inactive_expression_tail(&command.tail, context, path, locator, registry, event_log);
    let active_command = active_command_expression(command, context);
    check_command_context_arguments(
        active_command.context.as_ref(),
        context,
        path,
        locator,
        registry,
        event_log,
    );
    let shape = shape_for_command_expression(&active_command);
    let signature = resolved_command_signature(&shape, registry);
    let position = locator.locate_reference(&shape);
    let argument_expressions = command_expression_arguments(&active_command);
    let requirement_context =
        context_with_cast_expression_facts(argument_expressions.iter().copied(), context);
    let requirement_context = context_with_expression_results(
        argument_expressions.iter().copied(),
        &requirement_context,
        registry,
    );
    let actuals = argument_expressions
        .iter()
        .map(|expression| effective_key_for_expression(expression, &requirement_context, registry))
        .collect::<Vec<_>>();
    check_command_requirements(
        &signature,
        &actuals,
        Some(&shape.arg_groups),
        active_command.context.as_ref(),
        &requirement_context,
        path,
        position,
        registry,
        event_log,
    );
}

/// Checks command arguments while keeping a mapping literal's bound parameters
/// in scope for selector groups such as `:d{x_, z_}`. Those names are local to
/// the mapping literal but intentionally referenced by sibling command groups.
fn check_command_argument_expressions(
    command: &CommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut argument_context = context.clone();
    if placeholder_invocation_for_command_expression(command).is_some() {
        for expression in command_expression_arguments(command) {
            if let ExpressionKind::Mapping { lhs, .. } = &expression.kind
                && let Some(parameters) = mapping_pattern_names(lhs)
            {
                for parameter in parameters {
                    argument_context.declare_name(parameter);
                }
            }
        }
    }
    for expression in command_expression_arguments(command) {
        check_variadic_operand(
            expression,
            &argument_context,
            path,
            locator,
            registry,
            event_log,
        );
    }
}

/// Returns the concrete definition signature selected for a command invocation.
/// Validation reports ambiguity and missing-reference errors; type checking uses
/// the unresolved use-site shape as a harmless fallback so it does not duplicate
/// those diagnostics.
fn resolved_command_signature(shape: &SignatureShape, registry: &SignatureRegistry) -> String {
    resolve_definition_signature(shape, registry)
        .ok()
        .flatten()
        .unwrap_or(&shape.signature)
        .to_owned()
}

fn check_command_type_expression(
    command: &CommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    check_inactive_expression_tail(&command.tail, context, path, locator, registry, event_log);
    let active_command = active_command_expression(command, context);
    check_command_context_arguments(
        active_command.context.as_ref(),
        context,
        path,
        locator,
        registry,
        event_log,
    );
    let shape = shape_for_command_expression(&active_command);
    let signature = resolved_command_signature(&shape, registry);
    let position = locator.locate_reference(&shape);
    let argument_expressions = command_expression_arguments(&active_command);
    let requirement_context =
        context_with_cast_expression_facts(argument_expressions.iter().copied(), context);
    let requirement_context = context_with_expression_results(
        argument_expressions.iter().copied(),
        &requirement_context,
        registry,
    );
    let actuals = argument_expressions
        .iter()
        .map(|expression| effective_key_for_expression(expression, &requirement_context, registry))
        .collect::<Vec<_>>();
    if active_command.context.is_none()
        && command_type_is_nominal_without_arguments(&signature, &actuals, registry)
    {
        return;
    }
    check_command_requirements(
        &signature,
        &actuals,
        Some(&shape.arg_groups),
        active_command.context.as_ref(),
        &requirement_context,
        path,
        position,
        registry,
        event_log,
    );
}

fn check_command_predicate(
    command: &CommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    check_command_expression(command, context, path, locator, registry, event_log);
    let active_command = active_command_expression(command, context);
    check_command_argument_expressions(
        &active_command,
        context,
        path,
        locator,
        registry,
        event_log,
    );
}

fn check_infix_command(
    left: &Expression,
    command: &InfixCommand,
    right: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    check_inactive_expression_tail(&command.tail, context, path, locator, registry, event_log);
    let active_command = active_infix_command(command, context);
    let shape = shape_for_infix_command(&active_command);
    let position = locator.locate_reference(&shape);
    let mut argument_expressions = Vec::new();
    argument_expressions.push(left);
    argument_expressions.extend(infix_command_arguments(&active_command));
    argument_expressions.push(right);
    let requirement_context =
        context_with_cast_expression_facts(argument_expressions.iter().copied(), context);
    let requirement_context = context_with_expression_results(
        argument_expressions.iter().copied(),
        &requirement_context,
        registry,
    );
    let actuals = argument_expressions
        .iter()
        .map(|expression| effective_key_for_expression(expression, &requirement_context, registry))
        .collect::<Vec<_>>();
    check_command_requirements(
        &shape.signature,
        &actuals,
        Some(&shape.arg_groups),
        None,
        &requirement_context,
        path,
        position,
        registry,
        event_log,
    );
}

fn check_refined_command_type_expression(
    command: &RefinedCommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    check_refined_command_expression_inner(command, true, context, path, locator, registry, event_log);
}

fn check_refined_command_expression(
    command: &RefinedCommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    check_refined_command_expression_inner(command, false, context, path, locator, registry, event_log);
}

fn check_refined_command_expression_inner(
    command: &RefinedCommandExpression,
    is_type_expression: bool,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    check_inactive_refined_command_expression_arguments(
        command, context, path, locator, registry, event_log,
    );
    let active_command = active_refined_command_expression(command, context);
    let shape = shape_for_refined_command_expression(&active_command);
    let position = locator.locate_reference(&shape);
    let argument_expressions = refined_command_expression_arguments(&active_command);
    let requirement_context =
        context_with_cast_expression_facts(argument_expressions.iter().copied(), context);
    let requirement_context = context_with_expression_results(
        argument_expressions.iter().copied(),
        &requirement_context,
        registry,
    );
    let actuals = argument_expressions
        .iter()
        .map(|expression| effective_key_for_expression(expression, &requirement_context, registry))
        .collect::<Vec<_>>();
    if registry.type_infos.contains_key(&shape.signature) {
        if is_type_expression
            && command_type_is_nominal_without_arguments(&shape.signature, &actuals, registry)
        {
            return;
        }
        check_command_requirements(
            &shape.signature,
            &actuals,
            Some(&shape.arg_groups),
            None,
            &requirement_context,
            path,
            position,
            registry,
            event_log,
        );
        return;
    }

    let base_shape = shape_for_refined_command_base(&active_command);
    let base_expressions = refined_command_base_arguments(&active_command);
    let base_actuals = base_expressions
        .iter()
        .map(|expression| effective_key_for_expression(expression, &requirement_context, registry))
        .collect::<Vec<_>>();
    if !(is_type_expression
        && command_type_is_nominal_without_arguments(&base_shape.signature, &base_actuals, registry))
    {
        check_command_requirements(
            &base_shape.signature,
            &base_actuals,
            Some(&base_shape.arg_groups),
            None,
            &requirement_context,
            path,
            position,
            registry,
            event_log,
        );
    }

    let base_ty = key_for_refined_command_base(&active_command);
    for part in &active_command.parts {
        let part_shape = shape_for_refined_command_part(&active_command, part);
        let part_own_actuals = refined_command_part_own_arguments(part)
            .into_iter()
            .map(|expression| effective_key_for_expression(expression, &requirement_context, registry))
            .collect::<Vec<_>>();
        if registry.type_infos.contains_key(&part_shape.signature) {
            let mut full_part_actuals = part_own_actuals;
            full_part_actuals.extend(base_actuals.iter().cloned());
            check_command_requirements(
                &part_shape.signature,
                &full_part_actuals,
                Some(&part_shape.arg_groups),
                None,
                &requirement_context,
                path,
                position,
                registry,
                event_log,
            );
            continue;
        }

        let probe = TypeFact::RefinedIs {
            subject: "#".to_owned(),
            ty: key_for_refined_command_part(&active_command, part),
            signature: part_shape.signature.clone(),
            base_ty: base_ty.clone(),
            base_signature: base_shape.signature.clone(),
        };
        for resolved in resolve_inherited_refined_facts(&probe, &requirement_context, registry) {
            if let TypeFact::RefinedIs { ty, signature, .. } = resolved
                && let Some(anc_actuals) = actuals_for_refined_type_key(&signature, &ty)
            {
                check_command_requirements(
                    &signature,
                    &anc_actuals,
                    None,
                    None,
                    &requirement_context,
                    path,
                    position,
                    registry,
                    event_log,
                );
            }
        }
    }
}

fn active_command_expression(
    command: &CommandExpression,
    context: &TypeContext,
) -> CommandExpression {
    let mut active = command.clone();
    active.tail = active_expression_tail(&command.tail, context);
    active
}

fn active_infix_command(command: &InfixCommand, context: &TypeContext) -> InfixCommand {
    let mut active = command.clone();
    active.tail = active_expression_tail(&command.tail, context);
    active
}

fn active_infix_spec(spec: &InfixSpec, context: &TypeContext) -> InfixSpec {
    let mut active = spec.clone();
    active.tail = active_expression_tail(&spec.tail, context);
    if let Some(refinement) = &mut active.refinement {
        refinement.parts = refinement
            .parts
            .iter()
            .cloned()
            .map(|mut part| {
                part.tail = active_expression_tail(&part.tail, context);
                part
            })
            .collect();
    }
    active
}

fn active_refined_command_expression(
    command: &RefinedCommandExpression,
    context: &TypeContext,
) -> RefinedCommandExpression {
    let mut active = command.clone();
    active.tail = active_expression_tail(&command.tail, context);
    active.parts = command
        .parts
        .iter()
        .cloned()
        .map(|mut part| {
            part.tail = active_expression_tail(&part.tail, context);
            part
        })
        .collect();
    active
}

fn check_inactive_refined_command_expression_arguments(
    command: &RefinedCommandExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    for part in &command.parts {
        check_inactive_expression_tail(&part.tail, context, path, locator, registry, event_log);
    }
    check_inactive_expression_tail(&command.tail, context, path, locator, registry, event_log);
}

fn check_inactive_expression_tail(
    tail: &[CommandExpressionTailPart],
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    for part in tail
        .iter()
        .filter(|part| part.optional && !expression_tail_part_is_active(part, context))
    {
        for expression in part.args.iter().flat_map(|args| args.expressions.iter()) {
            check_expression(expression, context, path, locator, registry, event_log);
        }
    }
}

fn active_expression_tail(
    tail: &[CommandExpressionTailPart],
    context: &TypeContext,
) -> Vec<CommandExpressionTailPart> {
    tail.iter()
        .filter(|part| expression_tail_part_is_active(part, context))
        .cloned()
        .collect()
}

fn expression_tail_part_is_active(part: &CommandExpressionTailPart, context: &TypeContext) -> bool {
    !part.optional
        || part
            .args
            .iter()
            .flat_map(|args| args.expressions.iter())
            .all(|expression| expression_names_are_defined(expression, context))
}

fn expression_names_are_defined(expression: &Expression, context: &TypeContext) -> bool {
    let mut names = Vec::new();
    collect_defined_expression_names(expression, &mut names);
    names
        .iter()
        .all(|name| is_literal_name(name) || context.has_name(name))
}

fn collect_defined_expression_names(expression: &Expression, names: &mut Vec<String>) {
    match &expression.kind {
        ExpressionKind::Name(name) | ExpressionKind::InferredName(name) => names.push(name.clone()),
        ExpressionKind::VariadicSlice(slice) => {
            names.push(slice.name.clone());
            names.extend(variadic_slice_referenced_names(slice));
        }
        ExpressionKind::VariadicAssignment { target, value } => {
            names.push(target.name.clone());
            names.extend(variadic_slice_referenced_names(target));
            collect_defined_expression_names(value, names);
        }
        ExpressionKind::FunctionCall { name, arguments } => {
            names.push(name.clone());
            for argument in arguments {
                collect_defined_expression_names(argument, names);
            }
        }
        ExpressionKind::FunctionNamedCall { name, elements } => {
            names.push(name.clone());
            for element in elements {
                match &element.lhs {
                    FunctionNamedExpressionElementLhs::Name(name) => names.push(name.clone()),
                    FunctionNamedExpressionElementLhs::SubsetCall(subset) => {
                        collect_defined_subset_call_names(subset, names);
                    }
                }
                collect_defined_expression_names(&element.expression, names);
            }
        }
        ExpressionKind::MemberCall {
            owner, arguments, ..
        } => {
            collect_defined_expression_names(owner, names);
            for argument in arguments {
                collect_defined_expression_names(argument, names);
            }
        }
        ExpressionKind::MemberAccess { owner, .. } => {
            collect_defined_expression_names(owner, names)
        }
        ExpressionKind::Tuple(elements) => {
            for element in elements {
                if let TupleExpressionElement::Expression(expression) = element {
                    collect_defined_expression_names(expression, names);
                }
            }
        }
        ExpressionKind::Set(set) => {
            collect_defined_set_target_names(&set.target, names);
            for spec in &set.specs {
                collect_defined_expression_names(spec, names);
            }
            if let Some(predicate) = &set.predicate {
                collect_defined_set_predicate_names(predicate, names);
            }
        }
        ExpressionKind::Grouped { expression, .. }
        | ExpressionKind::Labeled { expression, .. }
        | ExpressionKind::Prefix { expression, .. }
        | ExpressionKind::Postfix { expression, .. } => {
            collect_defined_expression_names(expression, names)
        }
        ExpressionKind::SubsetCall(subset) => collect_defined_subset_call_names(subset, names),
        ExpressionKind::IndexedCall(call) => {
            names.push(call.target.clone());
            for index in &call.indices {
                collect_defined_expression_names(index, names);
            }
        }
        ExpressionKind::Command(command) => {
            for expression in command_expression_arguments(command) {
                collect_defined_expression_names(expression, names);
            }
        }
        ExpressionKind::BuiltinCommand(command) => {
            if let Some(name) = extract_symbol_for_name(command) {
                names.push(name);
            } else if let Some(arg) = extract_value_for_arg(command) {
                match arg {
                    ValueForArg::Name(name) | ValueForArg::SymbolFor(name) => {
                        names.push(name);
                    }
                }
            } else if let Some(SymbolicFormArg::Expression(expression)) =
                extract_symbolic_form_arg(command)
            {
                collect_defined_expression_names(&expression, names);
            }
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            collect_defined_expression_names(left, names);
            for expression in infix_command_arguments(command) {
                collect_defined_expression_names(expression, names);
            }
            collect_defined_expression_names(right, names);
        }
        ExpressionKind::InfixSpecStatement { left, spec, right } => {
            collect_defined_expression_names(left, names);
            for expression in infix_spec_arguments(spec) {
                collect_defined_expression_names(expression, names);
            }
            collect_defined_expression_names(right, names);
        }
        ExpressionKind::Binary { left, right, .. } => {
            collect_defined_expression_names(left, names);
            collect_defined_expression_names(right, names);
        }
        ExpressionKind::SpecStatement(statement) | ExpressionKind::SpecPredicate(statement) => {
            collect_defined_expression_names(&statement.subject, names);
            names.push(statement.name.clone());
        }
        ExpressionKind::SpecStatementExpr {
            subject, target, ..
        } => {
            collect_defined_expression_names(subject, names);
            collect_defined_expression_names(target, names);
        }
        ExpressionKind::SpecLiteral(literal) => match &literal.form {
            SpecLiteralForm::Is(ty) => collect_defined_type_expression_names(ty, names),
            SpecLiteralForm::Spec { target, .. } => collect_defined_expression_names(target, names),
        },
        ExpressionKind::Satisfies { subject, spec } => {
            collect_defined_expression_names(subject, names);
            collect_defined_expression_names(spec, names);
        }
        ExpressionKind::Mapping { lhs, rhs } => {
            collect_defined_expression_names(lhs, names);
            collect_defined_expression_names(rhs, names);
        }
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => {
            collect_defined_expression_names(subject, names);
            collect_defined_expression_names(collection, names);
        }
        ExpressionKind::FreshFor { symbol, target } => {
            collect_defined_expression_names(symbol, names);
            collect_defined_expression_names(target, names);
        }
        ExpressionKind::IsPredicate { subject, command }
        | ExpressionKind::IsNotPredicate { subject, command } => {
            collect_defined_expression_names(subject, names);
            for expression in command_expression_arguments(command) {
                collect_defined_expression_names(expression, names);
            }
        }
        ExpressionKind::IsBuiltinPredicate { subject, ty }
        | ExpressionKind::IsNotBuiltinPredicate { subject, ty } => {
            collect_defined_expression_names(subject, names);
            collect_defined_type_expression_names(ty, names);
        }
        ExpressionKind::IsRefinedPredicate { subject, command }
        | ExpressionKind::IsNotRefinedPredicate { subject, command } => {
            collect_defined_expression_names(subject, names);
            for expression in refined_command_expression_arguments(command) {
                collect_defined_expression_names(expression, names);
            }
        }
        ExpressionKind::IsType { subject, ty } => {
            collect_defined_expression_names(subject, names);
            collect_defined_type_expression_names(ty, names);
        }
        ExpressionKind::Coercion { ty, value, .. } => {
            collect_defined_type_expression_names(ty, names);
            collect_defined_expression_names(value, names);
        }
    }
}

fn collect_defined_type_expression_names(ty: &TypeExpression, names: &mut Vec<String>) {
    match ty {
        TypeExpression::Builtin { .. } => {}
        TypeExpression::Parameter { name, .. } => names.push(name.clone()),
        TypeExpression::Command(command) => {
            for expression in command_expression_arguments(command) {
                collect_defined_expression_names(expression, names);
            }
        }
        TypeExpression::RefinedCommand(command) => {
            for expression in refined_command_expression_arguments(command) {
                collect_defined_expression_names(expression, names);
            }
        }
        TypeExpression::Tuple(tuple) => {
            for spec in &tuple.elements {
                collect_defined_function_type_spec_names(spec, names);
            }
        }
        TypeExpression::Set(set) => match &set.element {
            SetTypeElement::Spec(spec) => collect_defined_function_type_spec_names(spec, names),
            SetTypeElement::Tuple(tuple) => {
                for spec in &tuple.elements {
                    collect_defined_function_type_spec_names(spec, names);
                }
            }
        },
        TypeExpression::Function(function_type) => {
            for spec in function_type
                .inputs
                .iter()
                .chain(std::iter::once(&function_type.output))
            {
                collect_defined_function_type_spec_names(spec, names);
            }
        }
    }
}

fn collect_defined_function_type_spec_names(spec: &FunctionTypeSpec, names: &mut Vec<String>) {
    match &spec.kind {
        FunctionTypeSpecKind::Is(ty) => collect_defined_type_expression_names(ty, names),
        FunctionTypeSpecKind::Spec { target, .. } => {
            collect_defined_expression_names(target, names)
        }
    }
}

fn collect_defined_set_target_names(target: &SetTarget, names: &mut Vec<String>) {
    match &target.kind {
        SetTargetKind::Name(name) => names.push(name.clone()),
        SetTargetKind::PlaceholderForm(form) => collect_defined_placeholder_form_names(form, names),
        SetTargetKind::Expression {
            expression,
            placeholders,
        } => {
            let mut expression_names = Vec::new();
            collect_defined_expression_names(expression, &mut expression_names);
            names.extend(
                expression_names
                    .into_iter()
                    .filter(|name| !placeholders.contains(name)),
            );
        }
        SetTargetKind::Alias { name, target } | SetTargetKind::Introduction { name, target } => {
            names.push(name.clone());
            collect_defined_set_target_names(target, names);
        }
        SetTargetKind::Function {
            name: function_name,
            arguments,
        } => {
            names.push(function_name.clone());
            for argument in arguments {
                collect_defined_set_target_names(argument, names);
            }
        }
        SetTargetKind::Tuple(elements) => {
            for element in elements {
                if let SetTargetElement::Target(target) = element {
                    collect_defined_set_target_names(target, names);
                }
            }
        }
    }
}

fn collect_defined_set_predicate_names(predicate: &SetPredicate, names: &mut Vec<String>) {
    match predicate {
        SetPredicate::Expression(expression) => collect_defined_expression_names(expression, names),
        SetPredicate::Definition { target, value, .. } => {
            collect_defined_set_target_names(target, names);
            collect_defined_expression_names(value, names);
        }
    }
}

fn collect_defined_placeholder_form_names(form: &PlaceholderForm, names: &mut Vec<String>) {
    match &form.kind {
        PlaceholderFormKind::Placeholder(placeholder) => names.push(placeholder.name.clone()),
        PlaceholderFormKind::Variadic(parameter) => {
            names.push(parameter.name.clone());
            if let Some(range) = &parameter.range {
                names.push(range.index.clone());
                names.push(range.length.clone());
            }
        }
        PlaceholderFormKind::Function {
            placeholder,
            arguments,
        } => {
            names.push(placeholder.name.clone());
            names.extend(arguments.iter().map(|argument| argument.name.clone()));
        }
    }
}

fn collect_defined_subset_call_names(subset: &SubsetCall, names: &mut Vec<String>) {
    match subset {
        SubsetCall::One { target, first, .. } => {
            names.push(target.clone());
            names.push(first.clone());
        }
        SubsetCall::Two {
            target,
            first,
            second,
            ..
        } => {
            names.push(target.clone());
            names.push(first.clone());
            names.push(second.clone());
        }
        SubsetCall::Nested {
            target,
            outer,
            inner_target,
            ..
        } => {
            names.push(target.clone());
            names.push(outer.clone());
            names.push(inner_target.clone());
        }
    }
}

fn command_type_is_nominal_without_arguments(
    signature: &str,
    actuals: &[String],
    registry: &SignatureRegistry,
) -> bool {
    actuals.is_empty()
        && registry
            .definitions
            .get(signature)
            .is_some_and(|definition| definition.kind == DefinitionKind::Declares)
}

fn validate_optional_enables(
    enables: &Option<EnablesSection>,
    context: &TypeContext,
    owner_shapes: &[HeaderShape],
    owner_subject: &str,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(enables) = enables else {
        return;
    };

    for item in &enables.arguments {
        match item {
            EnablesItem::Capability(group) => validate_capability_alias(
                &group.capability.argument,
                context,
                owner_shapes,
                owner_subject,
                path,
                locator,
                registry,
                event_log,
            ),
            EnablesItem::FromCapability(group) => {
                let child = context_with_from_declaration(
                    &group.from.argument,
                    context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
                validate_capability_alias(
                    &group.capability.argument,
                    &child,
                    owner_shapes,
                    owner_subject,
                    path,
                    locator,
                    registry,
                    event_log,
                );
            }
            EnablesItem::FromAs(group) => {
                let child = context_with_from_declaration(
                    &group.from.argument,
                    context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
                check_expression(
                    &group.as_.argument.left,
                    &child,
                    path,
                    locator,
                    registry,
                    event_log,
                );
                check_expression(
                    &group.as_.argument.right,
                    &child,
                    path,
                    locator,
                    registry,
                    event_log,
                );
            }
            EnablesItem::View(group) => {
                let statement = &group.as_.argument;
                let valid_subject = matches!(
                    &statement.subject.kind,
                    IsSubjectKind::Forms(forms)
                        if matches!(forms.as_slice(), [IsSubjectForm::Form(FormOrDeclaration {
                            kind: FormOrDeclarationKind::Name(_),
                            ..
                        })])
                );
                let valid_shape = valid_subject
                    && statement.expansion.is_none()
                    && statement.definition.is_some()
                    && matches!(statement.relation, Some(DeclarationRelation::Is(_)));
                if !valid_shape {
                    emit_error(
                        event_log,
                        path,
                        locator.locate_symbol("as"),
                        "A view `as:` must have the form `<symbol> := <expression> is <type>`",
                    );
                    continue;
                }

                let mut child = context.clone();
                introduce_declaration_statement_symbols(
                    statement, &mut child, path, locator, event_log,
                );
                declare_declaration_statement_subjects(statement, &mut child);
                complete_introduced_declaration_statement(
                    statement, &mut child, path, locator, registry, event_log,
                );
                if let Some(signifies) = &group.signifies {
                    check_clause(
                        &signifies.argument,
                        &child,
                        path,
                        locator,
                        registry,
                        event_log,
                    );
                }
            }
        }
    }
}

fn context_with_from_declaration(
    statement: &DeclarationStatement,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) -> TypeContext {
    let mut child = context.clone();
    introduce_declaration_statement_symbols(statement, &mut child, path, locator, event_log);
    declare_declaration_statement_subjects(statement, &mut child);
    complete_introduced_declaration_statement(
        statement, &mut child, path, locator, registry, event_log,
    );
    declare_declaration_collection_literal_target(statement, &mut child);
    child
}

fn declare_declaration_collection_literal_target(
    statement: &DeclarationStatement,
    context: &mut TypeContext,
) {
    if let Some(Expression {
        kind: ExpressionKind::Set(set),
        ..
    }) = &statement.definition
    {
        declare_set_target(&set.target, context);
    }
    if let Some(literal) = statement
        .definition
        .as_ref()
        .and_then(coercion_expression_set_literal)
    {
        declare_set_target(&literal.target, context);
    }
}

fn validate_optional_requires(
    requires: &Option<RequiresSection>,
    context: &TypeContext,
    owner_shapes: Option<&[HeaderShape]>,
    owner_subject: Option<&str>,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(requires) = requires else {
        return;
    };

    for item in &requires.arguments {
        match item {
            RequiresItem::Capability(group) => {
                if let (Some(owner_shapes), Some(owner_subject)) = (owner_shapes, owner_subject) {
                    validate_capability_alias(
                        &group.capability.argument,
                        context,
                        owner_shapes,
                        owner_subject,
                        path,
                        locator,
                        registry,
                        event_log,
                    );
                }
            }
            RequiresItem::Definition(group) => validate_definition_requirement(
                &group.definition.argument,
                context,
                path,
                locator,
                registry,
                event_log,
            ),
        }
    }
}

fn validate_capability_alias(
    capability: &AliasKind,
    context: &TypeContext,
    owner_shapes: &[HeaderShape],
    owner_subject: &str,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match capability {
        AliasKind::SpecOperator(alias) => validate_spec_operator_alias(
            alias,
            context,
            owner_subject,
            path,
            locator,
            registry,
            event_log,
        ),
        AliasKind::Expression(alias) => validate_provided_expression_alias(
            alias,
            context,
            owner_shapes,
            owner_subject,
            path,
            locator,
            registry,
            event_log,
        ),
    }
}

fn validate_definition_requirement(
    requirement: &DefinitionRequirement,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    check_inactive_expression_tail(
        &requirement.command.tail,
        context,
        path,
        locator,
        registry,
        event_log,
    );
    let active_command = active_command_expression(&requirement.command, context);
    let shape = shape_for_command_expression(&active_command);
    let signature = resolved_command_signature(&shape, registry);
    let position = locator.locate_reference(&shape);
    let argument_expressions = command_expression_arguments(&active_command);
    let requirement_context =
        context_with_cast_expression_facts(argument_expressions.iter().copied(), context);
    let requirement_context = context_with_expression_results(
        argument_expressions.iter().copied(),
        &requirement_context,
        registry,
    );
    let actuals = argument_expressions
        .iter()
        .map(|expression| {
            check_expression(expression, context, path, locator, registry, event_log);
            effective_key_for_expression(expression, &requirement_context, registry)
        })
        .collect::<Vec<_>>();
    check_command_requirements(
        &signature,
        &actuals,
        Some(&shape.arg_groups),
        active_command.context.as_ref(),
        &requirement_context,
        path,
        position,
        registry,
        event_log,
    );
    check_type_expression(&requirement.ty, context, path, locator, registry, event_log);

    if !signature_is_defined_value(&signature, registry) {
        emit_error(
            event_log,
            path,
            position,
            format!(
                "Required definition `{}` must reference a `Defines:` entry",
                key_for_command_expression(&active_command)
            ),
        );
        return;
    }

    let subject = key_for_command_expression(&active_command);
    let Some(required) = fact_from_type_key_assertion(subject.clone(), &requirement.ty, context)
    else {
        return;
    };
    let required = context.normalize_fact(&required);
    let established = defined_output_facts_for_key(&subject, context, registry)
        .iter()
        .any(|fact| {
            let mut seen = HashSet::new();
            fact_implies(fact, &required, context, registry, &mut seen)
        });
    if established {
        return;
    }

    emit_error(
        event_log,
        path,
        position,
        format!(
            "Required definition `{}` does not establish `{}`",
            subject,
            format_fact(&required)
        ),
    );
}

fn validate_spec_operator_alias(
    alias: &SpecOperatorAlias,
    context: &TypeContext,
    owner_subject: &str,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    check_name(
        &alias.placeholder_spec.name,
        context,
        path,
        locator,
        event_log,
    );
    if context.normalize_key(&alias.placeholder_spec.name) != context.normalize_key(owner_subject) {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&alias.placeholder_spec.name),
            format!(
                "Provided spec operator target `{}` must be the described item `{}`",
                alias.placeholder_spec.name, owner_subject
            ),
        );
    }

    let mut child = context.clone();
    declare_placeholder_form(&alias.placeholder_spec.placeholder_form, &mut child);

    validate_spec_operator_alias_target(&alias.target, &child, path, locator, registry, event_log);
}

fn validate_spec_operator_alias_target(
    target: &SpecOperatorAliasTarget,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match target {
        SpecOperatorAliasTarget::Conjunction(targets) => {
            for target in targets {
                validate_spec_operator_alias_target(
                    target, context, path, locator, registry, event_log,
                );
            }
        }
        SpecOperatorAliasTarget::IsOrSpec(target) => {
            check_is_or_spec_alias_target(target, context, path, locator, registry, event_log);
        }
        SpecOperatorAliasTarget::MemberOf(expression) => {
            check_expression(expression, context, path, locator, registry, event_log);
        }
        SpecOperatorAliasTarget::PlaceholderSpec(spec) => {
            // The subject placeholder is bound on the left of the arrow and is
            // already declared in this context; only the target name needs checking.
            // The spec is the rule's conclusion, so it need not be independently supported.
            check_name(&spec.name, context, path, locator, event_log);
        }
        SpecOperatorAliasTarget::Builtin(_) => {}
    }
}

fn validate_provided_expression_alias(
    alias: &ExpressionAlias,
    context: &TypeContext,
    owner_shapes: &[HeaderShape],
    owner_subject: &str,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    // A member capability's owner must be exactly the definition's subject, so
    // that `x.inv` provides `.inv` on values of this type.
    if let ExpressionAliasLhs::Member(member) = &alias.lhs
        && context.normalize_key(&member.owner) != context.normalize_key(owner_subject)
    {
        emit_error(
            event_log,
            path,
            locator.locate_symbol(&member.owner),
            format!(
                "Member capability owner `{}` must be the described item `{owner_subject}`",
                member.owner
            ),
        );
    }

    let mut child = context.clone();
    declare_expression_alias_lhs(&alias.lhs, &mut child);
    assume_provided_expression_alias_lhs_owner_types(
        &alias.lhs,
        owner_shapes,
        owner_subject,
        &mut child,
    );
    check_expression(
        &alias.expression,
        &child,
        path,
        locator,
        registry,
        event_log,
    );
}

fn declare_expression_alias_lhs(lhs: &ExpressionAliasLhs, context: &mut TypeContext) {
    match lhs {
        ExpressionAliasLhs::Form(form) => declare_form_or_declaration(form, context),
        ExpressionAliasLhs::Command(command) => {
            for form in command_header_forms(command) {
                declare_form_or_declaration(form, context);
            }
        }
        ExpressionAliasLhs::InfixCommand(command) => {
            for form in infix_header_forms(command) {
                declare_form_or_declaration(form, context);
            }
        }
        ExpressionAliasLhs::Member(member) => {
            context.declare_name(member.owner.clone());
            for argument in &member.arguments {
                context.declare_name(argument.name.clone());
            }
        }
    }
}

fn assume_provided_expression_alias_lhs_owner_types(
    lhs: &ExpressionAliasLhs,
    owner_shapes: &[HeaderShape],
    owner_subject: &str,
    context: &mut TypeContext,
) {
    if matches!(lhs, ExpressionAliasLhs::Member(_)) {
        // The owner of a member capability is the definition's subject, which
        // already carries its type in the checking context; nothing to assume.
        return;
    }
    let ExpressionAliasLhs::Form(form) = lhs else {
        return;
    };
    match &form.kind {
        FormOrDeclarationKind::InfixOperator { left, right, .. } => {
            assume_owner_type(&left.name, owner_shapes, context);
            assume_owner_type(&right.name, owner_shapes, context);
        }
        FormOrDeclarationKind::PrefixOperator { placeholder, .. }
        | FormOrDeclarationKind::PostfixOperator { placeholder, .. } => {
            assume_owner_type(&placeholder.name, owner_shapes, context);
        }
        FormOrDeclarationKind::FunctionDeclaration { name, form } => {
            let function_name = name.as_ref().unwrap_or(&form.name);
            if context.normalize_key(function_name) == context.normalize_key(owner_subject) {
                assume_owner_type(function_name, owner_shapes, context);
            }
        }
        FormOrDeclarationKind::Name(_)
        | FormOrDeclarationKind::MappingParameter { .. }
        | FormOrDeclarationKind::TupleDeclaration { .. }
        | FormOrDeclarationKind::SetDeclaration { .. } => {}
    }
}

fn assume_owner_type(subject: &str, owner_shapes: &[HeaderShape], context: &mut TypeContext) {
    for owner_shape in owner_shapes {
        context.add_fact(TypeFact::Is {
            subject: subject.to_owned(),
            ty: owner_shape.type_key.clone(),
            signature: owner_shape.shape.signature.clone(),
        });
    }
}

fn check_is_or_spec_alias_target(
    target: &IsOrSpec,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match target {
        IsOrSpec::Is(statement) => {
            check_is_subject(&statement.subject, context, path, locator, event_log);
            check_type_expression_requirements(
                &statement.ty,
                context,
                path,
                locator,
                registry,
                event_log,
            );
        }
        IsOrSpec::Spec(statement) => {
            check_spec_subject(&statement.subject, context, path, locator, event_log);
            check_name(&statement.name, context, path, locator, event_log);
            for fact in facts_from_is_or_spec(target) {
                check_spec_fact_supported(
                    &fact,
                    context,
                    path,
                    locator.locate_symbol(&statement.name),
                    registry,
                    event_log,
                );
            }
        }
    }
}

fn check_type_expression_requirements(
    ty: &TypeExpression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match ty {
        TypeExpression::Builtin { .. } | TypeExpression::Parameter { .. } => {}
        TypeExpression::Command(command) => {
            check_command_expression(command, context, path, locator, registry, event_log);
            let active_command = active_command_expression(command, context);
            check_command_argument_expressions(
                &active_command,
                context,
                path,
                locator,
                registry,
                event_log,
            );
        }
        TypeExpression::RefinedCommand(command) => {
            check_refined_command_expression(command, context, path, locator, registry, event_log);
            let active_command = active_refined_command_expression(command, context);
            for expression in refined_command_expression_arguments(&active_command) {
                check_expression(expression, context, path, locator, registry, event_log);
            }
        }
        TypeExpression::Tuple(tuple) => {
            for spec in &tuple.elements {
                check_function_type_spec(spec, context, path, locator, registry, event_log);
            }
        }
        TypeExpression::Set(set) => match &set.element {
            SetTypeElement::Spec(spec) => {
                check_function_type_spec(spec, context, path, locator, registry, event_log)
            }
            SetTypeElement::Tuple(tuple) => {
                for spec in &tuple.elements {
                    check_function_type_spec(spec, context, path, locator, registry, event_log);
                }
            }
        },
        TypeExpression::Function(function_type) => {
            for spec in function_type
                .inputs
                .iter()
                .chain(std::iter::once(&function_type.output))
            {
                check_function_type_spec(spec, context, path, locator, registry, event_log);
            }
        }
    }
}

fn check_command_requirements(
    signature: &str,
    actuals: &[String],
    actual_arg_groups: Option<&[ArgGroupShape]>,
    command_context: Option<&CommandContext>,
    context: &TypeContext,
    path: &Path,
    position: Option<SourcePosition>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(info) = registry.type_infos.get(signature) else {
        return;
    };

    let (mut substitutions, variadic_actuals) =
        command_parameter_substitutions(info, actuals, actual_arg_groups, context);

    let mut requirement_context = context.clone();
    add_command_context_cast_facts(command_context, &mut requirement_context);
    apply_command_context_bindings(
        command_context,
        info,
        context,
        &mut requirement_context,
        &mut substitutions,
        registry,
        path,
        position,
        event_log,
    );

    let initial_holes = collect_unbound_holes(info, &substitutions);
    for (left, right) in &info.substitutions {
        if initial_holes
            .iter()
            .any(|name| key_mentions_name(left, name) || key_mentions_name(right, name))
        {
            continue;
        }
        requirement_context.add_substitution(
            substitute_key(left, &substitutions),
            substitute_key(right, &substitutions),
        );
    }

    let solve_result = solve_command_holes(
        info,
        &initial_holes,
        &mut substitutions,
        &requirement_context,
        registry,
        true,
    );

    // Register any definition substitutions whose holes were just solved.
    if !initial_holes.is_empty() {
        for (left, right) in &info.substitutions {
            if solve_result
                .unsolved_holes
                .iter()
                .any(|name| key_mentions_name(left, name) || key_mentions_name(right, name))
            {
                continue;
            }
            requirement_context.add_substitution(
                substitute_key(left, &substitutions),
                substitute_key(right, &substitutions),
            );
        }
    }

    let mut conflicted_holes = BTreeSet::new();
    for conflict in &solve_result.conflicts {
        conflicted_holes.insert(conflict.hole.clone());
        emit_error(
            event_log,
            path,
            position,
            format!(
                "Unification conflict for implicit symbol `{}` in command `{signature}`: conflicting values `{}` and `{}`",
                conflict.hole, conflict.first_value, conflict.second_value,
            ),
        );
    }

    for requirement in &info.requirements {
        if conflicted_holes
            .iter()
            .any(|name| fact_mentions_name(requirement, name))
        {
            continue;
        }
        let mentions_unsolved_non_inferred = solve_result.unsolved_holes.iter().any(|name| {
            !info.inferred_parameters.contains(name) && fact_mentions_name(requirement, name)
        });
        if mentions_unsolved_non_inferred {
            continue;
        }
        for instantiated in instantiate_variadic_fact(
            requirement,
            &substitutions,
            &info.variadic_parameters,
            &variadic_actuals,
        ) {
            if !prove_fact_or_literal(&instantiated, &requirement_context, registry, 0) {
                let missing_conditions =
                    missing_membership_conditions(&instantiated, &requirement_context, registry);
                let condition_note = if missing_conditions.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; could not establish set condition(s): {}",
                        missing_conditions
                            .iter()
                            .map(|condition| format!("`{condition}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                emit_error(
                    event_log,
                    path,
                    position,
                    format!(
                        "Could not establish requirement `{}` for command `{signature}`{}",
                        format_fact(&instantiated),
                        condition_note,
                    ),
                );
            }
        }
    }

    // Even when a hole remains unassigned (no concrete value was forced by any
    // fact in scope), verify that all type constraints accumulated on that hole
    // are mutually compatible.
    for hole in &solve_result.unsolved_holes {
        if conflicted_holes.contains(hole) {
            continue;
        }
        check_unsolved_hole_type_compatibility(
            hole,
            signature,
            info,
            &substitutions,
            &solve_result.unsolved_holes,
            &requirement_context,
            registry,
            path,
            position,
            event_log,
        );
    }
}

fn missing_membership_conditions(
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<String> {
    let candidates = match required {
        TypeFact::MemberOf { .. } => vec![required.clone()],
        TypeFact::Spec {
            subject,
            operator,
            target,
        } => registry
            .spec_rules
            .iter()
            .filter(|rule| {
                rule.kind == SpecOperatorAliasKind::Iff
                    && &rule.operator == operator
                    && spec_rule_applies_to_target(rule, target, context, registry)
                    && (!rule.source_requires_literal
                        || collection_is_literal_or_has_body(target, context, registry))
            })
            .flat_map(|rule| spec_rule_direct_targets(rule, subject, target, context, registry))
            .collect(),
        _ => Vec::new(),
    };

    let mut result = Vec::new();
    for candidate in candidates {
        let TypeFact::MemberOf {
            subject,
            collection,
        } = candidate
        else {
            continue;
        };
        let literal = context
            .collection_literal(&collection)
            .cloned()
            .or_else(|| instantiated_collection_body(&collection, context, registry));
        let Some(literal) = literal else {
            continue;
        };
        for condition in
            missing_collection_literal_conditions(&subject, &literal, context, registry)
        {
            if !result.contains(&condition) {
                result.push(condition);
            }
        }
    }
    result
}

fn missing_collection_literal_conditions(
    subject: &str,
    literal: &SetExpression,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<String> {
    let Some(SetPredicate::Expression(predicate)) = &literal.predicate else {
        return Vec::new();
    };
    let mut substitutions = HashMap::new();
    if !bind_set_target_to_key(&literal.target, subject, &mut substitutions, context) {
        return vec![key_for_expression(predicate)];
    }
    let facts = collection_literal_predicate_facts(subject, literal, context);
    if facts.is_empty() {
        return vec![substitute_key(
            &key_for_expression(predicate),
            &substitutions,
        )];
    }
    facts
        .into_iter()
        .filter(|condition| !prove_fact(condition, context, registry))
        .map(|condition| format_fact(&condition))
        .collect()
}

fn collection_literal_predicate_facts(
    subject: &str,
    literal: &SetExpression,
    context: &TypeContext,
) -> Vec<TypeFact> {
    let mut substitutions = HashMap::new();
    if !bind_set_target_to_key(&literal.target, subject, &mut substitutions, context) {
        return Vec::new();
    }
    let mut child = context.clone();
    declare_set_target(&literal.target, &mut child);
    for spec in &literal.specs {
        if let Some(fact) = fact_from_expression_in_context(spec, &child) {
            child.add_fact(fact);
        }
    }
    facts_from_collection_literal_predicate(literal, &child, &substitutions)
}

/// Proves an ordinary fact, with one additional structural rule for literal
/// command arguments.  A literal does not need a nominal `literal is T` fact:
/// its components are checked against the structure declared by `T`.
fn prove_fact_or_literal(
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    depth: usize,
) -> bool {
    if prove_fact(required, context, registry) {
        return true;
    }
    if depth >= 16 {
        return false;
    }
    let Ok(expression) = crate::frontend::formulation::parse_expression(fact_subject(required))
    else {
        return false;
    };
    match &expression.kind {
        ExpressionKind::Mapping { .. } => {
            mapping_literal_establishes(&expression, required, context, registry, depth + 1)
        }
        ExpressionKind::Tuple(elements) => {
            tuple_literal_establishes(elements, required, context, registry, depth + 1)
        }
        ExpressionKind::Set(set) => {
            set_literal_establishes(set, required, context, registry, depth + 1)
        }
        _ => false,
    }
}

fn mapping_literal_establishes(
    expression: &Expression,
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    depth: usize,
) -> bool {
    let expected = if matches!(required, TypeFact::FunctionType { .. }) {
        Some(required.clone())
    } else {
        type_instance_output_facts(required, context, registry)
            .into_iter()
            .find(|fact| matches!(fact, TypeFact::FunctionType { .. }))
    };
    let Some(TypeFact::FunctionType {
        inputs,
        output,
        variadic_input,
        ..
    }) = expected
    else {
        return false;
    };
    let ExpressionKind::Mapping { lhs, rhs } = &expression.kind else {
        return false;
    };
    let Some(parameters) = mapping_pattern_names(lhs) else {
        return false;
    };
    if parameters.is_empty() {
        return false;
    }

    let mut literal_context = context.clone();
    for parameter in &parameters {
        literal_context.declare_name(parameter.clone());
    }
    if let Some(ty) = mapping_pattern_shared_type(lhs)
        && let Some((ty, signature)) = key_for_type_expression_in_context(ty, context)
    {
        for parameter in &parameters {
            literal_context.add_fact(TypeFact::Is {
                subject: parameter.clone(),
                ty: ty.clone(),
                signature: signature.clone(),
            });
        }
    } else {
        let binders = mapping_pattern_elements(lhs).unwrap_or_else(|| vec![lhs.as_ref()]);
        for binder in binders {
            if let Some(fact) = fact_from_expression_in_context(binder, &literal_context) {
                literal_context.add_fact(fact);
            }
        }
    }
    let literal_context = context_with_spec_reductions(&literal_context, registry);

    let input_checks = if variadic_input == FunctionVariadicInput::Tuple {
        if inputs.len() != 1 {
            return false;
        }
        parameters
            .iter()
            .map(|parameter| (&inputs[0], parameter.clone()))
            .collect::<Vec<_>>()
    } else {
        let Some(checks) = function_type_input_checks(&inputs, variadic_input, &parameters) else {
            return false;
        };
        checks
    };
    for (input, parameter) in input_checks {
        let required_input = instantiate_function_type_spec(input, &parameter);
        if !prove_fact_or_literal(&required_input, &literal_context, registry, depth) {
            return false;
        }
    }

    let literal_context = context_with_expression_result_facts(rhs, &literal_context, registry);
    let output_subject = effective_key_for_expression(rhs, &literal_context, registry);
    let required_output = instantiate_function_type_spec(&output, &output_subject);
    prove_fact_or_literal(&required_output, &literal_context, registry, depth)
}

fn tuple_literal_establishes(
    elements: &[TupleExpressionElement],
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    depth: usize,
) -> bool {
    let TypeFact::Is { ty, signature, .. } = required else {
        return false;
    };
    let Some(info) = registry.type_infos.get(signature) else {
        return false;
    };
    if info.component_shapes.len() != elements.len() {
        return false;
    }
    let element_keys = elements
        .iter()
        .map(|element| match element {
            TupleExpressionElement::Expression(expression) => key_for_expression(expression),
            TupleExpressionElement::Operator(operator) => operator.text.clone(),
        })
        .collect::<Vec<_>>();
    let mut substitutions = literal_type_parameter_substitutions(info, ty, context);
    if let Some(described) = &info.described {
        substitutions.insert(described.clone(), fact_subject(required).to_owned());
    }
    for (fact, actual) in info.component_types.iter().zip(&element_keys) {
        substitutions.insert(fact_subject(fact).to_owned(), actual.clone());
    }
    info.component_types.iter().all(|fact| {
        let instantiated = context.normalize_fact(&substitute_fact(fact, &substitutions));
        prove_fact_or_literal(&instantiated, context, registry, depth)
    })
}

fn set_literal_establishes(
    set: &SetExpression,
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    depth: usize,
) -> bool {
    let TypeFact::Is { ty, signature, .. } = required else {
        return false;
    };
    let Some(info) = registry.type_infos.get(signature) else {
        return false;
    };
    let Some(expected_target) = &info.set_element_target else {
        return false;
    };
    let mut substitutions = literal_type_parameter_substitutions(info, ty, context);
    if let Some(described) = &info.described {
        substitutions.insert(described.clone(), fact_subject(required).to_owned());
    }
    if !bind_set_target_to_key(
        expected_target,
        &key_for_set_target(&set.target),
        &mut substitutions,
        context,
    ) {
        return false;
    }

    let mut literal_context = context.clone();
    declare_set_target(&set.target, &mut literal_context);
    for spec in &set.specs {
        if let Some(fact) = fact_from_expression_in_context(spec, &literal_context) {
            literal_context.add_fact(fact);
        }
    }
    let literal_context = context_with_spec_reductions(&literal_context, registry);
    info.set_element_types.iter().all(|fact| {
        let instantiated = literal_context.normalize_fact(&substitute_fact(fact, &substitutions));
        prove_fact_or_literal(&instantiated, &literal_context, registry, depth)
    })
}

fn literal_type_parameter_substitutions(
    info: &DefinitionTypeInfo,
    ty: &str,
    context: &TypeContext,
) -> HashMap<String, String> {
    let actuals = actuals_for_type_key(&info.signature, ty).unwrap_or_default();
    info.parameters
        .iter()
        .zip(actuals)
        .map(|(parameter, actual)| (parameter.clone(), context.normalize_key(&actual)))
        .collect()
}

fn command_parameter_substitutions(
    info: &DefinitionTypeInfo,
    actuals: &[String],
    actual_arg_groups: Option<&[ArgGroupShape]>,
    context: &TypeContext,
) -> (HashMap<String, String>, HashMap<String, VariadicActual>) {
    if info.variadic_parameters.is_empty() || actual_arg_groups.is_none() {
        return (
            info.parameters
                .iter()
                .zip(actuals)
                .map(|(name, actual)| (name.clone(), context.normalize_key(actual)))
                .collect(),
            HashMap::new(),
        );
    }

    let actual_arg_groups = actual_arg_groups.expect("checked above");
    let mut variadic_shapes = HashMap::<String, (usize, Option<Vec<usize>>, bool, Option<String>)>::new();
    let mut variadics = info.variadic_parameters.iter();
    for (expected, actual) in info.arg_groups.iter().zip(actual_arg_groups) {
        if matches!(
            expected.count,
            ArgCount::Variadic { .. } | ArgCount::Variadic2D { .. }
        ) && let Some(parameter) = variadics.next()
        {
            match (&expected.count, &actual.count) {
                (ArgCount::Variadic { fixed, .. }, ArgCount::Exact(count)) => {
                    variadic_shapes.insert(
                        parameter.name.clone(),
                        (count.saturating_sub(*fixed), None, false, None),
                    );
                }
                (
                    ArgCount::Variadic { fixed, .. },
                    ArgCount::VariadicCall {
                        leading_fixed,
                        total_expressions,
                        symbolic_length,
                    },
                ) => {
                    let sym = if *leading_fixed == *fixed && *total_expressions == *fixed + 1 {
                        symbolic_length.clone()
                    } else {
                        None
                    };
                    variadic_shapes.insert(
                        parameter.name.clone(),
                        (total_expressions.saturating_sub(*fixed), None, true, sym),
                    );
                }
                (ArgCount::Variadic2D { .. }, ArgCount::Exact2D { row_lengths }) => {
                    variadic_shapes.insert(
                        parameter.name.clone(),
                        (row_lengths.iter().sum(), Some(row_lengths.clone()), false, None),
                    );
                }
                (ArgCount::Variadic2D { .. }, ArgCount::VariadicCall2D) => {
                    variadic_shapes.insert(parameter.name.clone(), (1, None, true, None));
                }
                _ => {}
            }
        }
    }

    let mut substitutions = HashMap::new();
    let mut grouped_actuals = HashMap::new();
    let mut actual_index = 0usize;
    for parameter in &info.parameters {
        if let Some((count, rows, is_symbolic_call, symbolic_length)) =
            variadic_shapes.get(parameter).cloned()
        {
            let end = (actual_index + count).min(actuals.len());
            let values = actuals[actual_index..end]
                .iter()
                .map(|actual| context.normalize_key(actual))
                .collect::<Vec<_>>();
            actual_index = end;
            substitutions.insert(parameter.clone(), format!("({})", values.join(",")));
            grouped_actuals.insert(
                parameter.clone(),
                VariadicActual {
                    values,
                    rows,
                    is_symbolic_call,
                    symbolic_length,
                },
            );
        } else if let Some(actual) = actuals.get(actual_index) {
            substitutions.insert(parameter.clone(), context.normalize_key(actual));
            actual_index += 1;
        }
    }

    for variadic in &info.variadic_parameters {
        let Some(actual) = grouped_actuals.get(&variadic.name) else {
            continue;
        };
        let values = &actual.values;
        if let Some(dimensions) = &variadic.dimensions {
            if let Some(rows) = &actual.rows {
                let row_count = rows.len();
                let column_count = rows.first().copied().unwrap_or(0);
                if let Some(length) = &dimensions.row_length {
                    substitutions.insert(length.clone(), row_count.to_string());
                }
                if let Some(length) = &dimensions.column_length {
                    substitutions.insert(length.clone(), column_count.to_string());
                }
                for (offset, value) in values.iter().enumerate() {
                    if column_count == 0 {
                        continue;
                    }
                    let row = dimensions.row_start + offset / column_count;
                    let column = dimensions.column_start + offset % column_count;
                    substitutions
                        .insert(format!("{}[{row},{column}]", variadic.name), value.clone());
                }
            }
        } else {
            if let Some(length) = &variadic.length {
                if actual.is_symbolic_call {
                    if let Some(sym) = &actual.symbolic_length {
                        substitutions.insert(length.clone(), sym.clone());
                    }
                } else {
                    substitutions.insert(length.clone(), values.len().to_string());
                    if let Some(last) = values.last() {
                        substitutions.insert(format!("{}[{length}]", variadic.name), last.clone());
                    }
                }
            }
            for (offset, value) in values.iter().enumerate() {
                let starts = if let Some(start) = variadic.explicit_start {
                    vec![start]
                } else if variadic.index.is_some() {
                    vec![variadic.start]
                } else {
                    vec![0, 1]
                };
                for start in starts {
                    substitutions.insert(
                        format!("{}[{}]", variadic.name, start + offset),
                        value.clone(),
                    );
                }
            }
        }
    }

    (substitutions, grouped_actuals)
}

fn instantiate_variadic_fact(
    fact: &TypeFact,
    substitutions: &HashMap<String, String>,
    parameters: &[VariadicParameter],
    actuals: &HashMap<String, VariadicActual>,
) -> Vec<TypeFact> {
    let rendered = format_fact(fact);
    let referenced = parameters
        .iter()
        .filter(|parameter| {
            (parameter.dimensions.is_some() && rendered.contains(&format!("{}[", parameter.name)))
                || rendered.contains(&format!("{}...", parameter.name))
                || rendered
                    .match_indices(&format!("{}[", parameter.name))
                    .any(|(start, _)| {
                        rendered[start..]
                            .split(']')
                            .next()
                            .is_some_and(|part| part.contains("..."))
                    })
        })
        .collect::<Vec<_>>();
    if referenced.is_empty() {
        return vec![substitute_fact(fact, substitutions)];
    }

    let count = referenced
        .iter()
        .filter_map(|parameter| {
            actuals
                .get(&parameter.name)
                .map(|actual| actual.values.len())
        })
        .min()
        .unwrap_or(0);
    (0..count)
        .map(|offset| {
            let mut element_substitutions = substitutions.clone();
            for parameter in &referenced {
                let Some(value) = actuals
                    .get(&parameter.name)
                    .and_then(|actual| actual.values.get(offset))
                else {
                    continue;
                };
                add_variadic_element_substitutions(
                    &mut element_substitutions,
                    parameter,
                    offset,
                    value,
                    actuals.get(&parameter.name),
                );
                let fact_subj = fact_subject(fact);
                if variadic_slice_base_name(fact_subj) == Some(parameter.name.as_str()) {
                    element_substitutions.insert(fact_subj.to_owned(), value.clone());
                }
            }
            substitute_fact(fact, &element_substitutions)
        })
        .collect()
}

fn add_variadic_element_substitutions(
    substitutions: &mut HashMap<String, String>,
    parameter: &VariadicParameter,
    offset: usize,
    value: &str,
    actual: Option<&VariadicActual>,
) {
    substitutions.insert(format!("{}...", parameter.name), value.to_owned());
    if let Some(dimensions) = &parameter.dimensions {
        substitutions.insert(
            format!(
                "{}[{},{}]",
                parameter.name, dimensions.row_index, dimensions.column_index
            ),
            value.to_owned(),
        );
        substitutions.insert(
            format_two_dimensional_parameter_slice(parameter),
            value.to_owned(),
        );
        substitutions.insert(format!("{}[...,...]", parameter.name), value.to_owned());
        if let Some(rows) = actual.and_then(|actual| actual.rows.as_ref()) {
            let columns = rows.first().copied().unwrap_or(0);
            if columns > 0 {
                let row = dimensions.row_start + offset / columns;
                let column = dimensions.column_start + offset % columns;
                substitutions.insert(
                    format!("{}[{row},{column}]", parameter.name),
                    value.to_owned(),
                );
            }
        }
        return;
    }
    if let Some(end) = &parameter.length {
        substitutions.insert(format!("{}...{end}", parameter.name), value.to_owned());
    }
    let starts = if let Some(start) = parameter.explicit_start {
        vec![start]
    } else if parameter.index.is_some() {
        vec![parameter.start]
    } else {
        vec![0, 1]
    };
    for start in &starts {
        substitutions.insert(
            format!("{}[{}]", parameter.name, start + offset),
            value.to_owned(),
        );
        substitutions.insert(format!("{}[{start}...]", parameter.name), value.to_owned());
        if let Some(index) = &parameter.index {
            substitutions.insert(
                format!("{}[{start}...{index}...]", parameter.name),
                value.to_owned(),
            );
        }
    }
    if let Some(index) = &parameter.index {
        substitutions.insert(format!("{}[{index}]", parameter.name), value.to_owned());
    }
    if let Some(end) = &parameter.length {
        for start in starts {
            substitutions.insert(
                format!("{}[{start}...{end}]", parameter.name),
                value.to_owned(),
            );
            if let Some(index) = &parameter.index {
                substitutions.insert(
                    format!("{}[{start}...{index}...{end}]", parameter.name),
                    value.to_owned(),
                );
            }
        }
    }
}

fn format_two_dimensional_parameter_slice(parameter: &VariadicParameter) -> String {
    let dimensions = parameter
        .dimensions
        .as_ref()
        .expect("called only for a 2D parameter");
    let rows = dimensions.row_length.as_deref().unwrap_or(".");
    let columns = dimensions.column_length.as_deref().unwrap_or(".");
    format!(
        "{}[{}...{}...{},{}...{}...{}]",
        parameter.name,
        dimensions.row_start,
        dimensions.row_index,
        rows,
        dimensions.column_start,
        dimensions.column_index,
        columns
    )
}

/// A strict unification conflict where constraints pin the same implicit hole
/// to two distinct normalized values.
#[derive(Clone, Debug, PartialEq, Eq)]
struct HoleUnificationConflict {
    hole: String,
    first_value: String,
    second_value: String,
}

#[derive(Clone, Debug, Default)]
struct HoleSolveResult {
    unsolved_holes: BTreeSet<String>,
    conflicts: Vec<HoleUnificationConflict>,
}

/// Collects all unbound implicit symbols ("holes") for a command use:
/// - `?`-suffixed inferred parameters (`inferred_parameters`)
/// - omitted optional-tail parameters (`hidden_parameters`)
/// - unbound definition-local `using:` parameters (`using_parameters`)
///
/// All three kinds are treated uniformly by the constraint unifier.
fn collect_unbound_holes(
    info: &DefinitionTypeInfo,
    substitutions: &HashMap<String, String>,
) -> BTreeSet<String> {
    let mut holes = BTreeSet::new();
    for name in info
        .inferred_parameters
        .iter()
        .chain(&info.hidden_parameters)
        .chain(&info.using_parameters)
    {
        if !substitutions.contains_key(name) {
            holes.insert(name.clone());
        }
    }
    holes
}

/// Solves implicit holes (`X?`, omitted optional tails, and unbound `using:`
/// symbols) by strict constraint unification against known facts in `context`.
///
/// - Holes are matched across all `TypeFact` forms (`Is`, `RefinedIs`,
///   `InfixSpec`, `Spec`, `MemberOf`, `FunctionType`), expanding known facts
///   through `extends:`, `Refines:`, `view: as:`, `Equivalent:`, and (in the
///   future) `means: is:`.
/// - Candidate-set backtracking handles relations with multiple witnesses in
///   scope (e.g. `A \:subset:/ \naturals` and `A \:subset:/ \reals`).
/// - If constraints force a hole to two distinct normalized values, a strict
///   `HoleUnificationConflict` is recorded.
/// - Holes not pinned by any matching constraint remain in `unsolved_holes`
///   (and are subsequently checked for pairwise type compatibility).
fn solve_command_holes(
    info: &DefinitionTypeInfo,
    initial_holes: &BTreeSet<String>,
    substitutions: &mut HashMap<String, String>,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_defined_outputs: bool,
) -> HoleSolveResult {
    let mut unsolved_holes = initial_holes.clone();
    let mut conflicts = Vec::new();
    if unsolved_holes.is_empty() {
        return HoleSolveResult {
            unsolved_holes,
            conflicts,
        };
    }

    let max_rounds = unsolved_holes.len() + 2;
    for _ in 0..max_rounds {
        if unsolved_holes.is_empty() {
            break;
        }
        let mut active_constraints: Vec<(TypeFact, Vec<HashMap<String, String>>)> = Vec::new();
        for requirement in &info.requirements {
            let partial = substitute_fact(requirement, substitutions);
            if !unsolved_holes
                .iter()
                .any(|hole| fact_mentions_name(&partial, hole))
            {
                continue;
            }
            // A constraint whose subject is itself an unsolved hole (e.g.
            // `U is \set`) constrains the hole's type rather than pinning it
            // to an arbitrary symbol in scope.
            if unsolved_holes.contains(fact_subject(&partial)) {
                continue;
            }
            let candidates = match_requirement_against_context(
                &partial,
                &unsolved_holes,
                context,
                registry,
                allow_defined_outputs,
            );
            if !candidates.is_empty() {
                active_constraints.push((partial, candidates));
            }
        }

        if active_constraints.is_empty() {
            break;
        }

        match solve_active_hole_constraints(
            &active_constraints,
            &info.requirements,
            substitutions,
            context,
            registry,
        ) {
            Ok(solution) => {
                if solution.is_empty() {
                    break;
                }
                for (name, value) in solution {
                    substitutions.insert(name.clone(), value);
                    unsolved_holes.remove(&name);
                }
            }
            Err(found_conflicts) => {
                for conflict in found_conflicts {
                    if !conflicts.iter().any(|existing: &HoleUnificationConflict| {
                        existing.hole == conflict.hole
                    }) {
                        conflicts.push(conflict);
                    }
                }
                break;
            }
        }
    }

    HoleSolveResult {
        unsolved_holes,
        conflicts,
    }
}

/// Gathers all candidate hole-binding maps produced by unifying `requirement`
/// against known facts for `requirement`'s subject in `context` (expanded via
/// `extends:`, `Refines:`, `view: as:`, `Equivalent:`, and defined outputs).
fn match_requirement_against_context(
    requirement: &TypeFact,
    holes: &BTreeSet<String>,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_defined_outputs: bool,
) -> Vec<HashMap<String, String>> {
    let subject_key = context.normalize_key(fact_subject(requirement));
    let mut queue: Vec<TypeFact> = context
        .facts
        .iter()
        .filter(|fact| context.normalize_key(fact_subject(fact)) == subject_key)
        .cloned()
        .collect();
    if allow_defined_outputs {
        queue.extend(defined_output_facts_for_key(&subject_key, context, registry));
        queue.extend(defined_value_view_facts_for_key(
            &subject_key,
            context,
            registry,
        ));
    }

    let mut seen = HashSet::new();
    let mut candidates: Vec<HashMap<String, String>> = Vec::new();

    while let Some(raw_fact) = queue.pop() {
        let fact = context.normalize_fact(&raw_fact);
        if !seen.insert(fact.clone()) {
            continue;
        }

        if let Some(bindings) = unify_fact_with_holes(requirement, &fact, holes, context)
            && !bindings.is_empty()
            && !candidates.contains(&bindings)
        {
            candidates.push(bindings);
        }

        // Expand through `extends:`, `Refines:`, `view: as:`, and `Equivalent:`
        // (and, in the future, `means: is:` via `expand_means_is_facts`).
        queue.extend(reduce_extension_fact(&fact, context, registry));
        queue.extend(reduce_refined_fact_with_options(
            &fact, context, registry, true,
        ));
        queue.extend(viewable_facts_from_fact(&fact, context, registry));
        queue.extend(equivalence_facts_from_fact(&fact, context, registry));
    }

    candidates
}

/// Produces equivalent `TypeFact`s for `fact` from registered `Equivalent:`
/// classes so unification can match across equivalent command signatures.
fn equivalence_facts_from_fact(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let TypeFact::Is {
        subject,
        ty,
        signature,
    } = fact
    else {
        return Vec::new();
    };
    let Some(actuals) = actuals_for_type_key(signature, ty) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for class in &registry.equivalence_classes {
        let Some(from_member) = class.member(signature) else {
            continue;
        };
        if from_member.params.len() != actuals.len() {
            continue;
        }
        let param_map = from_member
            .params
            .iter()
            .zip(&actuals)
            .map(|(param, actual)| (param.as_str(), context.normalize_key(actual)))
            .collect::<HashMap<_, _>>();
        for other in &class.members {
            if other.signature == *signature {
                continue;
            }
            let Some(other_info) = registry.type_infos.get(&other.signature) else {
                continue;
            };
            let subst = other
                .params
                .iter()
                .filter_map(|param| {
                    param_map
                        .get(param.as_str())
                        .map(|val| (param.clone(), val.clone()))
                })
                .collect::<HashMap<_, _>>();
            let other_ty = substitute_key(&other_info.type_key, &subst);
            result.push(TypeFact::Is {
                subject: subject.clone(),
                ty: other_ty,
                signature: other.signature.clone(),
            });
        }
    }
    result
}

/// Unifies a requirement `pattern` (containing holes) against a concrete
/// `actual` fact about the same subject, returning the hole bindings on match.
fn unify_fact_with_holes(
    pattern: &TypeFact,
    actual: &TypeFact,
    holes: &BTreeSet<String>,
    context: &TypeContext,
) -> Option<HashMap<String, String>> {
    let mut bindings = HashMap::new();
    let matched = match (pattern, actual) {
        (
            TypeFact::Is {
                ty: req_ty,
                signature: req_sig,
                ..
            },
            TypeFact::Is {
                ty: act_ty,
                signature: act_sig,
                ..
            },
        ) => req_sig == act_sig && unify_term_key(req_ty, act_ty, holes, context, &mut bindings),
        (
            TypeFact::RefinedIs {
                ty: req_ty,
                signature: req_sig,
                base_ty: req_base_ty,
                base_signature: req_base_sig,
                ..
            },
            TypeFact::RefinedIs {
                ty: act_ty,
                signature: act_sig,
                base_ty: act_base_ty,
                base_signature: act_base_sig,
                ..
            },
        ) => {
            req_sig == act_sig
                && req_base_sig == act_base_sig
                && unify_term_key(req_ty, act_ty, holes, context, &mut bindings)
                && unify_term_key(req_base_ty, act_base_ty, holes, context, &mut bindings)
        }
        (
            TypeFact::InfixSpec {
                signature: req_sig,
                args: req_args,
                target: req_target,
                ..
            },
            TypeFact::InfixSpec {
                signature: act_sig,
                args: act_args,
                target: act_target,
                ..
            },
        ) => {
            req_sig == act_sig
                && req_args.len() == act_args.len()
                && req_args
                    .iter()
                    .zip(act_args)
                    .all(|(r, a)| unify_term_key(r, a, holes, context, &mut bindings))
                && unify_term_key(req_target, act_target, holes, context, &mut bindings)
        }
        (
            TypeFact::Spec {
                operator: req_op,
                target: req_target,
                ..
            },
            TypeFact::Spec {
                operator: act_op,
                target: act_target,
                ..
            },
        ) => req_op == act_op && unify_term_key(req_target, act_target, holes, context, &mut bindings),
        (
            TypeFact::MemberOf {
                collection: req_col,
                ..
            },
            TypeFact::MemberOf {
                collection: act_col,
                ..
            },
        ) => unify_term_key(req_col, act_col, holes, context, &mut bindings),
        (
            TypeFact::FunctionType {
                inputs: req_inputs,
                output: req_output,
                variadic_input: req_var,
                ..
            },
            TypeFact::FunctionType {
                inputs: act_inputs,
                output: act_output,
                variadic_input: act_var,
                ..
            },
        ) => {
            req_var == act_var
                && req_inputs.len() == act_inputs.len()
                && req_inputs.iter().zip(act_inputs).all(|(r, a)| {
                    unify_function_type_fact_spec(r, a, holes, context, &mut bindings)
                })
                && unify_function_type_fact_spec(
                    req_output,
                    act_output,
                    holes,
                    context,
                    &mut bindings,
                )
        }
        _ => false,
    };
    matched.then_some(bindings)
}

fn unify_function_type_fact_spec(
    pattern: &FunctionTypeFactSpec,
    actual: &FunctionTypeFactSpec,
    holes: &BTreeSet<String>,
    context: &TypeContext,
    bindings: &mut HashMap<String, String>,
) -> bool {
    match (pattern, actual) {
        (
            FunctionTypeFactSpec::Is {
                ty: req_ty,
                signature: req_sig,
            },
            FunctionTypeFactSpec::Is {
                ty: act_ty,
                signature: act_sig,
            },
        ) => req_sig == act_sig && unify_term_key(req_ty, act_ty, holes, context, bindings),
        (
            FunctionTypeFactSpec::Spec {
                operator: req_op,
                target: req_target,
            },
            FunctionTypeFactSpec::Spec {
                operator: act_op,
                target: act_target,
            },
        ) => req_op == act_op && unify_term_key(req_target, act_target, holes, context, bindings),
        _ => false,
    }
}

/// Recursively unifies a pattern term key (which may be a hole name or a
/// compound command-type key containing holes inside `{...}` groups) against an
/// actual term key. Enforces strict consistency when the same hole appears more
/// than once.
fn unify_term_key(
    pattern: &str,
    actual: &str,
    holes: &BTreeSet<String>,
    context: &TypeContext,
    bindings: &mut HashMap<String, String>,
) -> bool {
    let pattern_trimmed = pattern.trim();
    let actual_norm = context.normalize_key(actual.trim());
    if holes.contains(pattern_trimmed) {
        if let Some(existing) = bindings.get(pattern_trimmed) {
            return existing == &actual_norm;
        }
        bindings.insert(pattern_trimmed.to_owned(), actual_norm);
        return true;
    }

    let (base_required, args_required) = command_type_key_args(pattern_trimmed);
    let (base_actual, args_actual) = command_type_key_args(&actual_norm);
    if !args_required.is_empty()
        && base_required == base_actual
        && args_required.len() == args_actual.len()
    {
        return args_required
            .iter()
            .zip(&args_actual)
            .all(|(r, a)| unify_term_key(r, a, holes, context, bindings));
    }

    context.normalize_key(pattern_trimmed) == actual_norm
}

/// Backtracking solver over active hole constraints.
///
/// Finds a consistent assignment choosing one candidate map per active
/// constraint. If multiple consistent assignments exist, prefers one whose
/// instantiated requirements all hold in `context`. If no consistent assignment
/// exists, returns the conflicting hole(s) and their disagreeing values.
fn solve_active_hole_constraints(
    active_constraints: &[(TypeFact, Vec<HashMap<String, String>>)],
    all_requirements: &[TypeFact],
    base_substitutions: &HashMap<String, String>,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Result<HashMap<String, String>, Vec<HoleUnificationConflict>> {
    const MAX_SOLUTIONS: usize = 64;
    let mut solutions: Vec<HashMap<String, String>> = Vec::new();
    let mut current: HashMap<String, String> = HashMap::new();

    fn backtrack(
        index: usize,
        active_constraints: &[(TypeFact, Vec<HashMap<String, String>>)],
        current: &mut HashMap<String, String>,
        solutions: &mut Vec<HashMap<String, String>>,
        max_solutions: usize,
    ) {
        if solutions.len() >= max_solutions {
            return;
        }
        if index == active_constraints.len() {
            solutions.push(current.clone());
            return;
        }
        for candidate in &active_constraints[index].1 {
            let compatible = candidate
                .iter()
                .all(|(k, v)| current.get(k).is_none_or(|existing| existing == v));
            if !compatible {
                continue;
            }
            let added: Vec<String> = candidate
                .keys()
                .filter(|k| !current.contains_key(*k))
                .cloned()
                .collect();
            for (k, v) in candidate {
                current.entry(k.clone()).or_insert_with(|| v.clone());
            }
            backtrack(index + 1, active_constraints, current, solutions, max_solutions);
            for k in added {
                current.remove(&k);
            }
        }
    }

    backtrack(0, active_constraints, &mut current, &mut solutions, MAX_SOLUTIONS);

    if let Some(first) = solutions.first() {
        if solutions.len() == 1 {
            return Ok(first.clone());
        }
        // When multiple candidate assignments are mutually consistent (e.g.
        // `A, B \:subset:/ S1` and `A, B \:subset:/ S2`), prefer one whose
        // instantiated requirements all hold (e.g. `S2 is \group`).
        for solution in &solutions {
            let mut merged = base_substitutions.clone();
            merged.extend(solution.iter().map(|(k, v)| (k.clone(), v.clone())));
            let all_ok = all_requirements.iter().all(|req| {
                let instantiated = substitute_fact(req, &merged);
                if solution.keys().any(|k| fact_mentions_name(req, k)) {
                    prove_fact_or_literal(&instantiated, context, registry, 0)
                } else {
                    true
                }
            });
            if all_ok {
                return Ok(solution.clone());
            }
        }
        return Ok(first.clone());
    }

    // No consistent assignment exists: identify each hole whose per-constraint
    // candidate sets have an empty intersection.
    let mut per_hole_sets: BTreeMap<String, Vec<BTreeSet<String>>> = BTreeMap::new();
    for (_, candidates) in active_constraints {
        let mut constraint_hole_values: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for candidate in candidates {
            for (hole, value) in candidate {
                constraint_hole_values
                    .entry(hole.clone())
                    .or_default()
                    .insert(value.clone());
            }
        }
        for (hole, values) in constraint_hole_values {
            per_hole_sets.entry(hole).or_default().push(values);
        }
    }

    let mut conflicts = Vec::new();
    for (hole, sets) in &per_hole_sets {
        let Some(first_set) = sets.first() else {
            continue;
        };
        let mut intersection = first_set.clone();
        let mut disagreeing_set = None;
        for next_set in &sets[1..] {
            let next_intersection: BTreeSet<String> = intersection
                .intersection(next_set)
                .cloned()
                .collect();
            if next_intersection.is_empty() {
                disagreeing_set = Some((intersection.clone(), next_set.clone()));
                break;
            }
            intersection = next_intersection;
        }
        if let Some((left, right)) = disagreeing_set
            && let (Some(v1), Some(v2)) = (left.iter().next(), right.iter().next())
        {
            conflicts.push(HoleUnificationConflict {
                hole: hole.clone(),
                first_value: v1.clone(),
                second_value: v2.clone(),
            });
        }
    }

    if conflicts.is_empty() {
        // Fallback when conflicts arise only across multi-hole joint tuples.
        if let Some((hole, sets)) = per_hole_sets.iter().next() {
            let mut distinct = BTreeSet::new();
            for set in sets {
                distinct.extend(set.iter().cloned());
            }
            let mut iter = distinct.into_iter();
            let first_value = iter.next().unwrap_or_default();
            let second_value = iter.next().unwrap_or_else(|| first_value.clone());
            conflicts.push(HoleUnificationConflict {
                hole: hole.clone(),
                first_value,
                second_value,
            });
        }
    }

    Err(conflicts)
}

/// Checks that all type constraints accumulated on an unsolved hole are
/// mutually compatible under `extends:`, `Refines:`, `view: as:`, `Equivalent:`,
/// and (in the future) `means: is:`.
fn check_unsolved_hole_type_compatibility(
    hole: &str,
    signature: &str,
    info: &DefinitionTypeInfo,
    substitutions: &HashMap<String, String>,
    unsolved_holes: &BTreeSet<String>,
    context: &TypeContext,
    registry: &SignatureRegistry,
    path: &Path,
    position: Option<SourcePosition>,
    event_log: &mut EventLog,
) {
    let mut type_constraints: Vec<TypeFact> = Vec::new();
    for requirement in &info.requirements {
        let partial = substitute_fact(requirement, substitutions);
        if fact_subject(&partial) == hole {
            let is_ground_type_constraint = match &partial {
                TypeFact::Is { ty, .. } => !unsolved_holes
                    .iter()
                    .any(|other| key_mentions_name(ty, other)),
                TypeFact::RefinedIs { ty, base_ty, .. } => !unsolved_holes
                    .iter()
                    .any(|other| {
                        key_mentions_name(ty, other) || key_mentions_name(base_ty, other)
                    }),
                _ => false,
            };
            if is_ground_type_constraint && !type_constraints.contains(&partial) {
                type_constraints.push(partial);
                continue;
            }
        }
        // Also collect type constraints induced by a command or spec-infix
        // requirement where `hole` appears in a parameter slot (e.g.
        // `A \:subset:/ U` induces `U is \set` from `\:subset:/`'s `when:`).
        if fact_mentions_name(&partial, hole) {
            for induced in induced_hole_type_constraints(&partial, hole, unsolved_holes, registry) {
                if !type_constraints.contains(&induced) {
                    type_constraints.push(induced);
                }
            }
        }
    }

    for i in 0..type_constraints.len() {
        for j in (i + 1)..type_constraints.len() {
            if !type_facts_compatible(
                &type_constraints[i],
                &type_constraints[j],
                context,
                registry,
            ) {
                emit_error(
                    event_log,
                    path,
                    position,
                    format!(
                        "Type conflict for implicit symbol `{hole}` in command `{signature}`: incompatible types `{}` and `{}`",
                        type_fact_type_display(&type_constraints[i]),
                        type_fact_type_display(&type_constraints[j]),
                    ),
                );
                return;
            }
        }
    }
}

fn type_fact_type_display(fact: &TypeFact) -> &str {
    match fact {
        TypeFact::Is { ty, .. } | TypeFact::RefinedIs { ty, .. } => ty.as_str(),
        _ => "",
    }
}

/// Extracts ground `Is` / `RefinedIs` type constraints on `hole` induced by a
/// command or spec-infix requirement in which `hole` occupies a parameter slot.
fn induced_hole_type_constraints(
    requirement: &TypeFact,
    hole: &str,
    unsolved_holes: &BTreeSet<String>,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let Some((sig, actuals)) = command_fact_signature_and_actuals(requirement) else {
        return Vec::new();
    };
    let Some(target_info) = registry.type_infos.get(&sig) else {
        return Vec::new();
    };
    let subst = target_info
        .parameters
        .iter()
        .zip(&actuals)
        .map(|(param, actual)| (param.clone(), actual.clone()))
        .collect::<HashMap<_, _>>();
    let mut induced = Vec::new();
    for req in &target_info.requirements {
        let instantiated = substitute_fact(req, &subst);
        if fact_subject(&instantiated) != hole {
            continue;
        }
        let is_ground = match &instantiated {
            TypeFact::Is { ty, .. } => !unsolved_holes
                .iter()
                .any(|other| key_mentions_name(ty, other)),
            TypeFact::RefinedIs { ty, base_ty, .. } => !unsolved_holes
                .iter()
                .any(|other| key_mentions_name(ty, other) || key_mentions_name(base_ty, other)),
            _ => false,
        };
        if is_ground && !induced.contains(&instantiated) {
            induced.push(instantiated);
        }
    }
    induced
}

fn rebind_type_fact_subject(fact: &TypeFact, subject: &str) -> TypeFact {
    match fact {
        TypeFact::Is { ty, signature, .. } => TypeFact::Is {
            subject: subject.to_owned(),
            ty: ty.clone(),
            signature: signature.clone(),
        },
        TypeFact::RefinedIs {
            ty,
            signature,
            base_ty,
            base_signature,
            ..
        } => TypeFact::RefinedIs {
            subject: subject.to_owned(),
            ty: ty.clone(),
            signature: signature.clone(),
            base_ty: base_ty.clone(),
            base_signature: base_signature.clone(),
        },
        other => other.clone(),
    }
}

fn base_is_fact(fact: &TypeFact) -> Option<TypeFact> {
    match fact {
        TypeFact::Is { .. } => Some(fact.clone()),
        TypeFact::RefinedIs {
            subject,
            base_ty,
            base_signature,
            ..
        } => Some(TypeFact::Is {
            subject: subject.clone(),
            ty: base_ty.clone(),
            signature: base_signature.clone(),
        }),
        _ => None,
    }
}

/// Checks whether two type constraints on the same unsolved hole are compatible.
///
/// Two types `T1` and `T2` are compatible if any of the following holds:
/// 1. Either is `\\anything`, or they are identical.
/// 2. `T1` implies `T2` or `T2` implies `T1` via `prove_fact` (which checks
///    `extends:`, `Refines:`, `Enables: view: as:`, `Equivalent:`, and casts).
/// 3. At least one is a refinement (`Refines:`) and their underlying base types
///    are compatible (e.g. `\(finite)::set` and `\(nonempty)::set`).
/// 4. There exists a declared type in `registry` that satisfies both `T1` and
///    `T2` (a common subtype / viewable witness).
///
/// NOTE (Future `means: is:` hook):
/// When `means: is:` is added (stating that type A can be treated as type B),
/// plug its rules into `fact_implies_with_options` (and, if needed,
/// `match_requirement_against_context`). Because `type_facts_compatible`
/// delegates implication and common-witness checks to `prove_fact`, any
/// `means: is:` edges registered there will automatically make A and B
/// compatible (or equivalent) for both bound and unsolved holes.
fn type_facts_compatible(
    first: &TypeFact,
    second: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    const PROBE_SUBJECT: &str = "__hole_probe__";
    let f1 = rebind_type_fact_subject(first, PROBE_SUBJECT);
    let f2 = rebind_type_fact_subject(second, PROBE_SUBJECT);
    if f1 == f2 {
        return true;
    }

    let is_top = |fact: &TypeFact| {
        matches!(
            fact,
            TypeFact::Is { signature, .. } if signature == "\\\\anything"
        )
    };
    if is_top(&f1) || is_top(&f2) {
        return true;
    }

    // Check direct/transitive implication in either direction (covers
    // `extends:`, `Refines:`, `view: as:`, `Equivalent:`, and future
    // `means: is:`).
    let mut probe1 = context.clone();
    probe1.declare_name(PROBE_SUBJECT.to_owned());
    probe1.add_fact(f1.clone());
    if prove_fact(&f2, &probe1, registry) {
        return true;
    }

    let mut probe2 = context.clone();
    probe2.declare_name(PROBE_SUBJECT.to_owned());
    probe2.add_fact(f2.clone());
    if prove_fact(&f1, &probe2, registry) {
        return true;
    }

    // Two refinements of compatible base types (e.g. `\(finite)::set` and
    // `\(nonempty)::set`, or a refinement and a subtype of its base) are
    // compatible.
    if (matches!(f1, TypeFact::RefinedIs { .. }) || matches!(f2, TypeFact::RefinedIs { .. }))
        && let (Some(b1), Some(b2)) = (base_is_fact(&f1), base_is_fact(&f2))
        && (b1 != f1 || b2 != f2)
        && type_facts_compatible(&b1, &b2, context, registry)
    {
        return true;
    }

    // Check whether any zero-parameter declared type in the collection implies
    // both `f1` and `f2` (common subtype or multi-view witness).
    for (cand_sig, entry) in &registry.definitions {
        if entry.kind != DefinitionKind::Declares {
            continue;
        }
        let Some(cand_info) = registry.type_infos.get(cand_sig) else {
            continue;
        };
        if !cand_info.parameters.is_empty() {
            continue;
        }
        let cand_fact = TypeFact::Is {
            subject: PROBE_SUBJECT.to_owned(),
            ty: cand_info.type_key.clone(),
            signature: cand_sig.clone(),
        };
        let mut probe = context.clone();
        probe.declare_name(PROBE_SUBJECT.to_owned());
        probe.add_fact(cand_fact);
        if prove_fact(&f1, &probe, registry) && prove_fact(&f2, &probe, registry) {
            return true;
        }
    }

    false
}

/// Splits a command-type key into its base (with `{...}` argument groups removed)
/// and the ordered contents of those groups: `\function:on{A}:to{B}` becomes
/// (`\function:on:to`, [`A`, `B`]).
fn command_type_key_args(key: &str) -> (String, Vec<String>) {
    let bytes = key.as_bytes();
    let mut base = String::new();
    let mut args = Vec::new();
    let mut index = 0;
    let mut segment_start = 0;
    while index < bytes.len() {
        if bytes[index] == b'{' {
            base.push_str(&key[segment_start..index]);
            let mut depth = 1usize;
            let mut end = index + 1;
            while end < bytes.len() {
                match bytes[end] {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                end += 1;
            }
            args.push(key[index + 1..end].to_string());
            index = end + 1;
            segment_start = index;
        } else {
            index += 1;
        }
    }
    base.push_str(&key[segment_start..]);
    (base, args)
}

fn check_command_context_arguments(
    command_context: Option<&CommandContext>,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(command_context) = command_context else {
        return;
    };

    let mut local_context = context.clone();
    for argument in &command_context.arguments {
        match argument {
            CommandContextArgument::Assignment { value, .. } => {
                check_expression(value, &local_context, path, locator, registry, event_log);
            }
            CommandContextArgument::Declaration(statement) => {
                assume_declaration_statement(
                    statement,
                    &mut local_context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
            }
            CommandContextArgument::Expression(expression) => {
                check_expression(
                    expression,
                    &local_context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
            }
            CommandContextArgument::Text(_) => {}
        }
    }
}

fn apply_command_context_bindings(
    command_context: Option<&CommandContext>,
    info: &DefinitionTypeInfo,
    context: &TypeContext,
    requirement_context: &mut TypeContext,
    substitutions: &mut HashMap<String, String>,
    registry: &SignatureRegistry,
    path: &Path,
    position: Option<SourcePosition>,
    event_log: &mut EventLog,
) {
    let Some(command_context) = command_context else {
        return;
    };

    let parameters = command_context_parameters(command_context.kind, info);
    if parameters.is_empty() {
        emit_error(
            event_log,
            path,
            position,
            format!(
                "Command `{}` does not accept `{}`",
                info.signature,
                command_context_label(command_context.kind)
            ),
        );
    }

    for argument in &command_context.arguments {
        match argument {
            CommandContextArgument::Assignment { name, value, .. } => {
                if !parameters.iter().any(|parameter| parameter == name) {
                    emit_error(
                        event_log,
                        path,
                        position,
                        format!(
                            "Unknown `{}` parameter `{name}` for command `{}`",
                            command_context_label(command_context.kind),
                            info.signature
                        ),
                    );
                    continue;
                }
                substitutions.insert(
                    name.clone(),
                    requirement_context.normalize_key(&effective_key_for_expression(
                        value,
                        requirement_context,
                        registry,
                    )),
                );
            }
            CommandContextArgument::Declaration(statement) => {
                apply_command_context_declaration(
                    statement,
                    command_context.kind,
                    &parameters,
                    context,
                    requirement_context,
                    substitutions,
                    path,
                    position,
                    event_log,
                    info,
                );
            }
            CommandContextArgument::Expression(expression) => {
                if parameters.len() == 1 {
                    substitutions.insert(
                        parameters[0].clone(),
                        requirement_context.normalize_key(&effective_key_for_expression(
                            expression,
                            requirement_context,
                            registry,
                        )),
                    );
                }
                if let Some(fact) = fact_from_expression_in_context(expression, requirement_context)
                {
                    let normalized = requirement_context.normalize_fact(&fact);
                    requirement_context.add_fact(normalized);
                }
            }
            CommandContextArgument::Text(_) => {}
        }
    }

    for parameter in parameters {
        if !substitutions.contains_key(parameter) {
            emit_error(
                event_log,
                path,
                position,
                format!(
                    "Missing `{}` value for parameter `{parameter}` on command `{}`",
                    command_context_label(command_context.kind),
                    info.signature
                ),
            );
        }
    }
}

fn apply_command_context_declaration(
    statement: &DeclarationStatement,
    kind: CommandContextKind,
    parameters: &[String],
    context: &TypeContext,
    requirement_context: &mut TypeContext,
    substitutions: &mut HashMap<String, String>,
    path: &Path,
    position: Option<SourcePosition>,
    event_log: &mut EventLog,
    info: &DefinitionTypeInfo,
) {
    declare_is_subject(&statement.subject, requirement_context);
    if let Some(expansion) = &statement.expansion {
        declare_is_subject(expansion, requirement_context);
    }
    if let Some((left, right)) = declaration_substitution(statement) {
        requirement_context.add_substitution(left, right);
    }
    for fact in facts_from_declaration_statement_in_context(statement, requirement_context) {
        let normalized = requirement_context.normalize_fact(&fact);
        requirement_context.add_fact(normalized);
    }

    if parameters.len() != 1 {
        return;
    }
    let subjects = declaration_subject_keys(statement);
    let Some(subject) = subjects.first() else {
        return;
    };
    if subjects.len() > 1 {
        emit_error(
            event_log,
            path,
            position,
            format!(
                "Shorthand `{}` for command `{}` must identify exactly one value",
                command_context_label(kind),
                info.signature
            ),
        );
        return;
    }
    substitutions.insert(parameters[0].clone(), context.normalize_key(subject));
}

fn command_context_parameters<'a>(
    kind: CommandContextKind,
    info: &'a DefinitionTypeInfo,
) -> &'a [String] {
    match kind {
        CommandContextKind::Using => &info.using_parameters,
        CommandContextKind::Given => &info.given_parameters,
    }
}

fn command_context_label(kind: CommandContextKind) -> &'static str {
    match kind {
        CommandContextKind::Using => "#using",
        CommandContextKind::Given => "#given",
    }
}

fn fact_mentions_name(fact: &TypeFact, name: &str) -> bool {
    match fact {
        TypeFact::Is { subject, ty, .. } => {
            key_mentions_name(subject, name) || key_mentions_name(ty, name)
        }
        TypeFact::Spec {
            subject, target, ..
        } => key_mentions_name(subject, name) || key_mentions_name(target, name),
        TypeFact::InfixSpec {
            subject,
            args,
            target,
            ..
        } => {
            key_mentions_name(subject, name)
                || args.iter().any(|arg| key_mentions_name(arg, name))
                || key_mentions_name(target, name)
        }
        TypeFact::RefinedIs {
            subject,
            ty,
            base_ty,
            ..
        } => {
            key_mentions_name(subject, name)
                || key_mentions_name(ty, name)
                || key_mentions_name(base_ty, name)
        }
        TypeFact::MemberOf {
            subject,
            collection,
        } => key_mentions_name(subject, name) || key_mentions_name(collection, name),
        TypeFact::FunctionType {
            subject,
            inputs,
            output,
            ..
        } => {
            key_mentions_name(subject, name)
                || inputs
                    .iter()
                    .any(|spec| function_type_spec_mentions_name(spec, name))
                || function_type_spec_mentions_name(output, name)
        }
    }
}

fn function_type_spec_mentions_name(spec: &FunctionTypeFactSpec, name: &str) -> bool {
    match spec {
        FunctionTypeFactSpec::Is { ty, .. } => key_mentions_name(ty, name),
        FunctionTypeFactSpec::Spec { target, .. } => key_mentions_name(target, name),
    }
}

fn prove_fact(required: &TypeFact, context: &TypeContext, registry: &SignatureRegistry) -> bool {
    prove_fact_with_options(required, context, registry, true)
}

fn prove_fact_without_viewable(
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    prove_fact_with_options(required, context, registry, false)
}

fn prove_fact_with_options(
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_viewable: bool,
) -> bool {
    let mut spec_seen = HashSet::new();
    prove_fact_threaded(required, context, registry, allow_viewable, &mut spec_seen)
}

fn prove_fact_threaded(
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_viewable: bool,
    spec_seen: &mut HashSet<TypeFact>,
) -> bool {
    let required = context.normalize_fact(required);
    if builtin_fact_holds(&required, registry) {
        return true;
    }
    if context
        .facts
        .iter()
        .any(|fact| context.normalize_fact(fact) == required)
    {
        return true;
    }
    if composite_refined_requirement_holds(&required, context, registry, allow_viewable, spec_seen)
    {
        return true;
    }
    if inherited_refined_requirement_holds(&required, context, registry, allow_viewable, spec_seen)
    {
        return true;
    }

    let mut seen = HashSet::new();
    if allow_viewable
        && defined_value_view_implies_required(&required, context, registry, &mut seen)
    {
        return true;
    }
    if defined_output_facts_for_key(fact_subject(&required), context, registry)
        .iter()
        .any(|fact| {
            fact_implies_with_options(
                fact,
                &required,
                context,
                registry,
                &mut seen,
                allow_viewable,
            )
        })
    {
        return true;
    }

    if context.facts.iter().any(|fact| {
        fact_implies_with_options(
            fact,
            &required,
            context,
            registry,
            &mut seen,
            allow_viewable,
        )
    }) {
        return true;
    }

    if let Some(base) = indexed_or_variadic_base_name(fact_subject(&required)) {
        let req_subject = fact_subject(&required);
        for fact in &context.facts {
            if variadic_slice_base_name(fact_subject(fact)) == Some(base) {
                let rebound = rebind_fact_subject_direct(fact, req_subject);
                if fact_implies_with_options(
                    &rebound,
                    &required,
                    context,
                    registry,
                    &mut seen,
                    allow_viewable,
                ) {
                    return true;
                }
            }
        }
    }

    if allow_viewable && simple_view_fact_implies_required(&required, context, registry, spec_seen)
    {
        return true;
    }

    // Numeric spellings are ordinary names first: an explicit fact in the
    // current scope wins. Only after local/derived facts fail do the global
    // `Specify:` categories provide their fallback type.
    if !context.has_name(fact_subject(&required))
        && let Some(fact) = numeric_literal_fact(fact_subject(&required), registry)
        && fact_implies_with_options(
            &fact,
            &required,
            context,
            registry,
            &mut seen,
            allow_viewable,
        )
    {
        return true;
    }

    // An iff capability can prove its source requirement from all of its targets,
    // the reverse of `reduce_spec_fact`'s forward materialization. One-way `:->`
    // rules are deliberately ignored here. `spec_seen` guards reduction cycles.
    match &required {
        TypeFact::Spec { .. } => spec_requirement_holds_via_provider(
            &required,
            context,
            registry,
            allow_viewable,
            spec_seen,
        ),
        TypeFact::MemberOf {
            subject,
            collection,
        } => {
            let literal = collection_literal_for_membership(collection, context, registry);
            let facts = literal
                .as_ref()
                .map(|literal| facts_from_collection_literal_membership(subject, literal, context))
                .unwrap_or_default();
            collection_membership_predicate_is_reversible(subject, literal.as_ref(), context)
                && !facts.is_empty()
                && facts.iter().all(|fact| {
                    prove_fact_threaded(fact, context, registry, allow_viewable, spec_seen)
                })
        }
        _ => false,
    }
}

/// Multiple adjectives are a conjunction: a value has
/// `\(commutative, associative)::T` when it has the same underlying `T` and
/// each constituent refinement, even if those facts were inherited through
/// different definitions.
fn composite_refined_requirement_holds(
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_viewable: bool,
    spec_seen: &mut HashSet<TypeFact>,
) -> bool {
    let TypeFact::RefinedIs {
        subject,
        ty,
        signature,
        base_ty,
        base_signature,
    } = required
    else {
        return false;
    };
    let parts = refined_part_facts(subject, ty, signature, base_ty, base_signature);
    if parts.len() < 2 {
        return false;
    }
    let base = TypeFact::Is {
        subject: subject.clone(),
        ty: base_ty.clone(),
        signature: base_signature.clone(),
    };
    prove_fact_threaded(&base, context, registry, allow_viewable, spec_seen)
        && parts
            .iter()
            .all(|part| prove_fact_threaded(part, context, registry, allow_viewable, spec_seen))
}

/// An inherited subtype refinement (e.g. `Fc is \(nonempty)::set.of.sets`
/// where `\set.of.sets` extends `\set` and `\(nonempty)::set` refines `\set`)
/// holds whenever the subject satisfies both the subtype (`Fc is \set.of.sets`)
/// and the inherited supertype refinement (`Fc is \(nonempty)::set`).
fn inherited_refined_requirement_holds(
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_viewable: bool,
    spec_seen: &mut HashSet<TypeFact>,
) -> bool {
    let TypeFact::RefinedIs {
        subject,
        signature,
        base_ty,
        base_signature,
        ..
    } = required
    else {
        return false;
    };
    if registry.definitions.contains_key(signature) {
        return false;
    }
    let resolved = resolve_inherited_refined_facts(required, context, registry);
    if resolved.is_empty() {
        return false;
    }
    if !spec_seen.insert(required.clone()) {
        return false;
    }
    let base = TypeFact::Is {
        subject: subject.clone(),
        ty: base_ty.clone(),
        signature: base_signature.clone(),
    };
    let holds = prove_fact_threaded(&base, context, registry, allow_viewable, spec_seen)
        && resolved
            .iter()
            .any(|ancestor| prove_fact_threaded(ancestor, context, registry, allow_viewable, spec_seen));
    spec_seen.remove(required);
    holds
}

fn collection_literal_for_membership(
    collection: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<SetExpression> {
    if let Some(literal) = context.collection_literal(collection) {
        return Some(literal.clone());
    }
    instantiated_collection_body(collection, context, registry)
}

fn collection_membership_predicate_is_reversible(
    subject: &str,
    literal: Option<&SetExpression>,
    context: &TypeContext,
) -> bool {
    let Some(literal) = literal else {
        return false;
    };
    match &literal.predicate {
        None | Some(SetPredicate::Definition { .. }) => true,
        Some(SetPredicate::Expression(_)) => {
            !collection_literal_predicate_facts(subject, literal, context).is_empty()
        }
    }
}

fn numeric_literal_fact(subject: &str, registry: &SignatureRegistry) -> Option<TypeFact> {
    let specification = if is_decimal_literal(subject) {
        registry.numeric_specifications.decimal.as_ref()
    } else if subject == "0" {
        registry
            .numeric_specifications
            .zero_or_positive_int
            .as_ref()
    } else if is_positive_integer_literal(subject) {
        registry.numeric_specifications.positive_int.as_ref()
    } else if is_negative_integer_literal(subject) {
        registry.numeric_specifications.int.as_ref()
    } else {
        None
    }?;
    Some(TypeFact::Is {
        subject: subject.to_owned(),
        ty: specification.ty.clone(),
        signature: specification.signature.clone(),
    })
}

fn is_decimal_literal(value: &str) -> bool {
    let value = value.strip_prefix('-').unwrap_or(value);
    let Some((whole, fractional)) = value.split_once('.') else {
        return false;
    };
    !whole.is_empty()
        && !fractional.is_empty()
        && whole.chars().all(|ch| ch.is_ascii_digit())
        && fractional.chars().all(|ch| ch.is_ascii_digit())
}

fn is_positive_integer_literal(value: &str) -> bool {
    !value.is_empty()
        && value != "0"
        && value.chars().all(|ch| ch.is_ascii_digit())
        && value.chars().any(|ch| ch != '0')
}

fn is_negative_integer_literal(value: &str) -> bool {
    value
        .strip_prefix('-')
        .is_some_and(is_positive_integer_literal)
}

/// Whether a spec requirement holds because a capability that provides its
/// operator reduces it to facts that themselves hold. Each providing capability
/// is an independent way to satisfy the spec (so the rules are tried
/// disjunctively), while all of a single capability's target facts must hold.
fn spec_requirement_holds_via_provider(
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_viewable: bool,
    spec_seen: &mut HashSet<TypeFact>,
) -> bool {
    let TypeFact::Spec {
        subject,
        operator,
        target,
    } = required
    else {
        return false;
    };
    if !spec_seen.insert(required.clone()) {
        return false;
    }
    for rule in &registry.spec_rules {
        if rule.kind != SpecOperatorAliasKind::Iff {
            continue;
        }
        if &rule.operator != operator {
            continue;
        }
        if !spec_rule_applies_to_target(rule, target, context, registry) {
            continue;
        }
        if rule.source_requires_literal
            && !collection_is_literal_or_has_body(target, context, registry)
        {
            continue;
        }
        let targets = spec_rule_direct_targets(rule, subject, target, context, registry);
        if !targets.is_empty()
            && targets
                .iter()
                .all(|fact| prove_fact_threaded(fact, context, registry, allow_viewable, spec_seen))
        {
            return true;
        }
    }
    false
}

/// The facts a spec rule reduces `subject "op" target` to, substituted but not
/// recursively reduced. Mirrors the per-rule branch of [`reduce_spec_fact`].
fn spec_rule_direct_targets(
    rule: &SpecOperatorRule,
    subject: &str,
    target: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let mut substitutions = HashMap::from([
        (rule.placeholder.clone(), subject.to_owned()),
        (rule.target.clone(), target.to_owned()),
    ]);
    let param_subs: HashMap<String, String> = if rule.owner_is_defined_value {
        let normalized_target = context.normalize_key(target);
        if let Some((sig, actuals)) = infix_command_signature_and_actuals_from_key(&normalized_target)
            .or_else(|| command_signature_and_actuals_from_key(&normalized_target))
        {
            let owner_actuals = if sig == rule.owner_signature {
                actuals
            } else {
                equivalent_member_actuals(
                    &sig,
                    &actuals,
                    &rule.owner_signature,
                    context,
                    registry,
                )
                .unwrap_or(actuals)
            };
            rule.owner_parameters
                .iter()
                .zip(owner_actuals)
                .map(|(parameter, actual)| (parameter.clone(), context.normalize_key(&actual)))
                .collect()
        } else {
            HashMap::new()
        }
    } else {
        HashMap::new()
    };
    substitutions.extend(param_subs.clone());
    for (left, right) in &rule.substitutions {
        let substituted_left = substitute_key(left, &param_subs);
        let substituted_right = substitute_key(right, &param_subs);
        substitutions.insert(substituted_left, substituted_right);
    }
    if let Some(source_subject) = &rule.source_subject {
        substitutions.insert(source_subject.clone(), target.to_owned());
    }

    spec_alias_target_facts(&rule.target_alias, rule, &substitutions, context)
}

fn spec_alias_target_facts(
    alias: &SpecOperatorAliasTarget,
    rule: &SpecOperatorRule,
    substitutions: &HashMap<String, String>,
    context: &TypeContext,
) -> Vec<TypeFact> {
    let mut result = Vec::new();
    match alias {
        SpecOperatorAliasTarget::Conjunction(targets) => {
            for target_alias in targets {
                result.extend(spec_alias_target_facts(
                    target_alias,
                    rule,
                    substitutions,
                    context,
                ));
            }
        }
        SpecOperatorAliasTarget::Builtin(_) => {}
        SpecOperatorAliasTarget::IsOrSpec(target_alias) => {
            for next in facts_from_is_or_spec(target_alias) {
                result.push(context.normalize_fact(&substitute_fact(&next, &substitutions)));
            }
        }
        SpecOperatorAliasTarget::MemberOf(target_alias) => {
            if rule.source_subject.is_none() {
                return result;
            }
            if let Some(next) = fact_from_expression(target_alias) {
                result.push(context.normalize_fact(&substitute_fact(&next, &substitutions)));
            }
        }
        SpecOperatorAliasTarget::PlaceholderSpec(target_alias) => {
            if let Some(subject) = placeholder_pattern_name(&target_alias.placeholder_form) {
                let next = TypeFact::Spec {
                    subject,
                    operator: target_alias.operator.clone(),
                    target: target_alias.name.clone(),
                };
                result.push(context.normalize_fact(&substitute_fact(&next, &substitutions)));
            }
        }
    }
    result
}

fn builtin_fact_holds(required: &TypeFact, registry: &SignatureRegistry) -> bool {
    let TypeFact::Is {
        subject, signature, ..
    } = required
    else {
        return false;
    };

    match signature.as_str() {
        BUILTIN_ANYTHING_SIGNATURE => true,
        BUILTIN_EXPRESSION_SIGNATURE => true,
        BUILTIN_STATEMENT_SIGNATURE => key_is_statement(subject, registry),
        BUILTIN_SPECIFICATION_SIGNATURE => key_is_specification(subject),
        BUILTIN_TYPE_SIGNATURE => key_is_type(subject, registry),
        BUILTIN_SYMBOL_SIGNATURE => key_is_symbol(subject),
        BUILTIN_SYMBOLIC_FORM_SIGNATURE => key_is_symbolic_form(subject),
        _ => false,
    }
}

fn key_is_symbol(key: &str) -> bool {
    unwrap_symbol_for_key(key).is_some()
}

fn key_is_symbolic_form(key: &str) -> bool {
    unwrap_symbolic_form_of_key(key).is_some()
}

fn key_is_type(key: &str, registry: &SignatureRegistry) -> bool {
    command_signature_from_key(key)
        .as_deref()
        .is_some_and(|signature| signature_has_kind(signature, DefinitionKind::Declares, registry))
        || infix_command_signatures_from_key(key)
            .iter()
            .any(|signature| signature_has_kind(signature, DefinitionKind::Declares, registry))
}

fn key_is_statement(key: &str, registry: &SignatureRegistry) -> bool {
    key_is_builtin_clause_command(key)
        || key_contains_top_level(key, " is? ")
        || key_contains_top_level(key, " is_not? ")
        || key_contains_top_level(key, " = ")
        || key_contains_top_level(key, " != ")
        || key_contains_top_level(key, " freshFor ")
        || key_contains_top_level_quoted_spec(key, true)
        || key_contains_top_level_infix_spec(key, true)
        || key_is_states_command_reference(key, registry)
}

fn key_is_builtin_clause_command(key: &str) -> bool {
    [
        "\\\\not",
        "\\\\and",
        "\\\\allOf",
        "\\\\or",
        "\\\\anyOf",
        "\\\\oneOf",
        "\\\\exists",
        "\\\\existsUnique",
        "\\\\forAll",
        "\\\\if",
        "\\\\have",
        "\\\\let",
        "\\\\piecewise",
    ]
    .iter()
    .any(|prefix| {
        key == *prefix
            || key
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('{') || rest.starts_with(':'))
    })
}

fn key_is_specification(key: &str) -> bool {
    key_contains_top_level(key, " is ")
        || key_contains_top_level_quoted_spec(key, false)
        || key_contains_top_level_infix_spec(key, false)
}

fn key_contains_top_level(key: &str, pattern: &str) -> bool {
    let mut index = 0;
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;

    while index < key.len() {
        let rest = &key[index..];
        if rest.starts_with(pattern) && paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 {
            return true;
        }

        let Some(ch) = rest.chars().next() else {
            return false;
        };
        match ch {
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ => {}
        }
        index += ch.len_utf8();
    }

    false
}

fn key_contains_top_level_quoted_spec(key: &str, predicate: bool) -> bool {
    let mut search_start = 0;
    while search_start < key.len() {
        let Some(relative_start) = key[search_start..].find('"') else {
            return false;
        };
        let start = search_start + relative_start;
        if !key_is_top_level_at(key, start) {
            search_start = start + '"'.len_utf8();
            continue;
        }

        let after_open = start + '"'.len_utf8();
        let Some(relative_end) = key[after_open..].find('"') else {
            return false;
        };
        let after_close = after_open + relative_end + '"'.len_utf8();
        if key[after_close..].starts_with('?') == predicate {
            return true;
        }

        search_start = after_close;
    }

    false
}

fn key_contains_top_level_infix_spec(key: &str, predicate: bool) -> bool {
    let mut search_start = 0;
    while search_start < key.len() {
        let Some(relative_start) = key[search_start..].find("\\:") else {
            return false;
        };
        let start = search_start + relative_start;
        if !key_is_top_level_at(key, start) {
            search_start = start + "\\:".len();
            continue;
        }

        let Some((end, is_predicate)) = find_infix_spec_key_end(key, start) else {
            return false;
        };
        if is_predicate == predicate {
            return true;
        }

        search_start = end;
    }

    false
}

fn key_is_top_level_at(key: &str, target: usize) -> bool {
    let mut index = 0;
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;

    while index < target {
        let Some(ch) = key[index..].chars().next() else {
            return false;
        };
        match ch {
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ => {}
        }
        index += ch.len_utf8();
    }

    paren_depth == 0 && brace_depth == 0 && bracket_depth == 0
}

fn find_infix_spec_key_end(key: &str, start: usize) -> Option<(usize, bool)> {
    let mut index = start + "\\:".len();
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;

    while index < key.len() {
        let rest = &key[index..];
        if paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 {
            if rest.starts_with("?:/") {
                return Some((index + "?:/".len(), true));
            }
            if rest.starts_with(":/") {
                return Some((index + ":/".len(), false));
            }
        }

        let ch = rest.chars().next()?;
        match ch {
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ => {}
        }
        index += ch.len_utf8();
    }

    None
}

fn key_is_states_command_reference(key: &str, registry: &SignatureRegistry) -> bool {
    command_signature_from_key(key)
        .as_deref()
        .is_some_and(|signature| signature_has_kind(signature, DefinitionKind::States, registry))
        || infix_command_signatures_from_key(key)
            .iter()
            .any(|signature| signature_has_kind(signature, DefinitionKind::States, registry))
}

fn signature_has_kind(signature: &str, kind: DefinitionKind, registry: &SignatureRegistry) -> bool {
    registry
        .definitions
        .get(signature)
        .is_some_and(|definition| definition.kind == kind)
}

fn command_signature_from_key(key: &str) -> Option<String> {
    let key = strip_command_context_key_suffix(key);
    if !key.starts_with('\\') || key.starts_with("\\.") || key.starts_with("\\:") {
        return None;
    }

    let mut signature = String::new();
    let mut index = 0;
    while index < key.len() {
        let rest = &key[index..];
        if rest.starts_with('{') {
            index += find_balanced_group_end(rest, '{', '}')?;
            continue;
        }
        if rest.starts_with('(') {
            index += find_balanced_group_end(rest, '(', ')')?;
            continue;
        }

        let ch = rest.chars().next()?;
        signature.push(ch);
        index += ch.len_utf8();
    }

    Some(signature)
}

fn strip_command_context_key_suffix(key: &str) -> &str {
    let using_index = find_top_level_key_substring(key, "#using");
    let given_index = find_top_level_key_substring(key, "#given");
    match (using_index, given_index) {
        (Some(left), Some(right)) => &key[..left.min(right)],
        (Some(index), None) | (None, Some(index)) => &key[..index],
        (None, None) => key,
    }
}

fn find_top_level_key_substring(key: &str, needle: &str) -> Option<usize> {
    let mut search_start = 0;
    while search_start < key.len() {
        let Some(relative_start) = key[search_start..].find(needle) else {
            return None;
        };
        let start = search_start + relative_start;
        if key_is_top_level_at(key, start) {
            return Some(start);
        }
        search_start = start + needle.len();
    }
    None
}

fn infix_command_signatures_from_key(key: &str) -> Vec<String> {
    let mut signatures = Vec::new();
    let mut search_start = 0;

    while search_start < key.len() {
        let Some(relative_start) = key[search_start..].find("\\.") else {
            break;
        };
        let start = search_start + relative_start;
        let Some(end) = find_infix_command_key_end(key, start) else {
            break;
        };
        if let Some(signature) = infix_command_signature_from_key_segment(&key[start..end]) {
            signatures.push(signature);
        }
        search_start = end;
    }

    signatures
}

fn find_infix_command_key_end(key: &str, start: usize) -> Option<usize> {
    let mut index = start + "\\.".len();
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;

    while index < key.len() {
        let rest = &key[index..];
        if rest.starts_with("./") && paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 {
            return Some(index + "./".len());
        }

        let ch = rest.chars().next()?;
        match ch {
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ => {}
        }
        index += ch.len_utf8();
    }

    None
}

fn infix_command_signature_from_key_segment(segment: &str) -> Option<String> {
    let body = segment.strip_prefix("\\.")?.strip_suffix("./")?;
    let mut signature = "\\.".to_owned();
    let mut index = 0;

    while index < body.len() {
        let rest = &body[index..];
        if rest.starts_with('{') {
            index += find_balanced_group_end(rest, '{', '}')?;
            continue;
        }

        let ch = rest.chars().next()?;
        signature.push(ch);
        index += ch.len_utf8();
    }

    signature.push_str("./");
    Some(signature)
}

fn fact_implies(
    fact: &TypeFact,
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
) -> bool {
    fact_implies_with_options(fact, required, context, registry, seen, true)
}

fn fact_implies_with_options(
    fact: &TypeFact,
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
    allow_viewable: bool,
) -> bool {
    let fact = context.normalize_fact(fact);
    if &fact == required {
        return true;
    }
    if !seen.insert(fact.clone()) {
        return false;
    }

    if function_type_implies_required(&fact, required, context, registry, seen, allow_viewable) {
        return true;
    }

    if cast_as_fact_implies_required(&fact, required, context, registry, seen, allow_viewable) {
        return true;
    }

    if allow_viewable && viewable_fact_implies_required(&fact, required, context, registry, seen) {
        return true;
    }

    if allow_viewable
        && let Some((viewed, child)) = rewrite_fact_through_simple_view(&fact, context, registry)
        && fact_implies_with_options(&viewed, required, &child, registry, seen, true)
    {
        return true;
    }

    if equivalence_fact_implies_required(&fact, required, context, registry) {
        return true;
    }

    // NOTE (Future `means: is:` hook):
    // When `means: is:` (declaring that type A can be treated as type B) is
    // implemented, expand/check `means: is:` rules here alongside `extends:`,
    // `view: as:`, and `Equivalent:`. Doing so will automatically integrate
    // `means: is:` into:
    //   - `prove_fact` / bound-hole requirement checking, and
    //   - `type_facts_compatible` for unsolved-hole compatibility checking.
    // Also mirror the expansion in `match_requirement_against_context` so
    // unification can match constraints across `means: is:` edges.

    for extended in reduce_extension_fact(&fact, context, registry) {
        if fact_implies_with_options(&extended, required, context, registry, seen, allow_viewable) {
            return true;
        }
    }

    for reduced in reduce_refined_fact_with_options(&fact, context, registry, allow_viewable) {
        if fact_implies_with_options(&reduced, required, context, registry, seen, allow_viewable) {
            return true;
        }
    }

    if matches!(fact, TypeFact::Spec { .. } | TypeFact::MemberOf { .. }) {
        let mut spec_seen = HashSet::new();
        for reduced in reduce_spec_or_member_fact(&fact, context, registry, &mut spec_seen) {
            if fact_implies_with_options(
                &reduced,
                required,
                context,
                registry,
                seen,
                allow_viewable,
            ) {
                return true;
            }
        }
    }

    false
}

/// Applies a view declared directly on a `Defines:` value.
///
/// Type views normally start from an `is` fact whose type signature owns the
/// view. A defined command is already a value, so match the command itself and
/// instantiate the view onto that value.
fn defined_value_view_implies_required(
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
) -> bool {
    defined_value_view_facts_for_key(fact_subject(required), context, registry)
        .iter()
        .any(|viewed| fact_implies(viewed, required, context, registry, seen))
}

fn defined_value_view_facts_for_key(
    subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let subject = context.normalize_key(subject);
    let Some((signature, actuals)) = infix_command_signature_and_actuals_from_key(&subject)
        .or_else(|| command_signature_and_actuals_from_key(&subject))
    else {
        return Vec::new();
    };
    if !signature_is_defined_value(&signature, registry) {
        return Vec::new();
    }

    let mut targets = vec![(signature.clone(), actuals.clone())];
    if signature_has_kind(&signature, DefinitionKind::Equivalent, registry) {
        targets.extend(equivalent_defined_members(&signature, &actuals, context, registry));
    }

    let mut result = Vec::new();
    for (target_sig, target_actuals) in targets {
        for rule in registry
            .viewable_rules
            .iter()
            .filter(|rule| rule.source_signature == target_sig)
        {
            let mut substitutions = rule
                .parameters
                .iter()
                .zip(&target_actuals)
                .map(|(name, actual)| (name.clone(), context.normalize_key(actual)))
                .collect::<HashMap<_, _>>();
            substitutions.insert(rule.source_subject.clone(), subject.clone());
            substitutions.insert(rule.target_subject.clone(), subject.clone());
            result.push(context.normalize_fact(&substitute_fact(&rule.target, &substitutions)));
        }
    }
    result
}

/// Rewrites a fact through a view whose right-hand side is a name or a tuple of
/// names. A named component is qualified by the concrete owner (`value..N`) and
/// checked in the component context; arbitrary expressions intentionally do not
/// participate in this propagation.
fn simple_view_fact_implies_required(
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    spec_seen: &mut HashSet<TypeFact>,
) -> bool {
    let Some((rewritten, child)) = rewrite_fact_through_simple_view(required, context, registry)
    else {
        return false;
    };
    prove_fact_threaded(&rewritten, &child, registry, true, spec_seen)
}

fn rewrite_fact_through_simple_view(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<(TypeFact, TypeContext)> {
    let viewed_key = match fact {
        TypeFact::Spec { target, .. } => target,
        TypeFact::MemberOf { collection, .. } => collection,
        _ => return None,
    };
    let (replacement, child) = simple_view_target_for_key(viewed_key, context, registry)?;
    let replacement = effective_key_for_expression(&replacement, &child, registry);
    let rewritten = match fact {
        TypeFact::Spec {
            subject, operator, ..
        } => TypeFact::Spec {
            subject: subject.clone(),
            operator: operator.clone(),
            target: replacement,
        },
        TypeFact::MemberOf { subject, .. } => TypeFact::MemberOf {
            subject: subject.clone(),
            collection: replacement,
        },
        _ => unreachable!(),
    };
    let rewritten = child.normalize_fact(&rewritten);
    if rewritten == *fact {
        return None;
    }
    Some((rewritten, child))
}

fn simple_view_target_for_key(
    owner_key: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<(Expression, TypeContext)> {
    let owner_key = context.normalize_key(owner_key);
    let (signature, actuals) = infix_command_signature_and_actuals_from_key(&owner_key)
        .or_else(|| command_signature_and_actuals_from_key(&owner_key))?;
    if !signature_is_defined_value(&signature, registry) {
        return None;
    }
    let owner = crate::frontend::formulation::parse_expression(&owner_key).ok()?;

    let mut targets = vec![(signature.clone(), actuals.clone())];
    if signature_has_kind(&signature, DefinitionKind::Equivalent, registry) {
        targets.extend(equivalent_defined_members(&signature, &actuals, context, registry));
    }

    targets.into_iter().find_map(|(target_sig, target_actuals)| {
        registry
            .viewable_rules
            .iter()
            .filter(|rule| rule.source_signature == target_sig)
            .find_map(|rule| {
                let expression_substitutions = rule
                    .parameters
                    .iter()
                    .zip(&target_actuals)
                    .filter_map(|(name, actual)| {
                        crate::frontend::formulation::parse_expression(actual)
                            .ok()
                            .map(|expression| (name.clone(), expression))
                    })
                    .collect::<HashMap<_, _>>();
                let view = substitute_expression(&rule.view_expression, &expression_substitutions);
                qualify_simple_view_expression(&owner, &view, &rule.source_subject, context, registry)
            })
    })
}

fn qualify_simple_view_expression(
    owner: &Expression,
    view: &Expression,
    owner_subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<(Expression, TypeContext)> {
    match &view.kind {
        ExpressionKind::Name(name) if name == owner_subject => {
            Some((owner.clone(), context.clone()))
        }
        ExpressionKind::Name(name) => {
            direct_component_access_expression(owner, name, &[], context, registry)
        }
        ExpressionKind::Tuple(elements) => {
            let mut child = context.clone();
            let mut qualified = Vec::with_capacity(elements.len());
            for element in elements {
                let TupleExpressionElement::Expression(expression) = element else {
                    return None;
                };
                let (expression, next) = qualify_simple_view_expression(
                    owner,
                    expression,
                    owner_subject,
                    &child,
                    registry,
                )?;
                child = next;
                qualified.push(TupleExpressionElement::Expression(expression));
            }
            Some((
                Expression::new(view.span, ExpressionKind::Tuple(qualified)),
                child,
            ))
        }
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            qualify_simple_view_expression(owner, expression, owner_subject, context, registry)
        }
        _ => None,
    }
}

fn viewable_fact_implies_required(
    fact: &TypeFact,
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
) -> bool {
    viewable_facts_from_fact(fact, context, registry)
        .iter()
        .any(|viewed| fact_implies(viewed, required, context, registry, seen))
}

/// Instantiates every view owned by the command-backed fact. Views apply to
/// infix specification facts as well as ordinary `is` facts: for example,
/// `H \:subgroup:/ G` may expose `H` as a `\group`.
fn viewable_facts_from_fact(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let fact = context.normalize_fact(fact);
    let (signature, actuals) = match &fact {
        // Preserve the longstanding behavior for an ordinary `is` fact: a
        // non-parameterized view still applies if its type key has no actuals.
        TypeFact::Is { ty, signature, .. } => (
            signature.clone(),
            actuals_for_type_key(signature, ty).unwrap_or_default(),
        ),
        _ => {
            let Some(command) = command_fact_signature_and_actuals(&fact) else {
                return Vec::new();
            };
            command
        }
    };
    let subject = fact_subject(&fact).to_owned();

    registry
        .viewable_rules
        .iter()
        .filter(|rule| rule.source_signature == signature)
        .map(|rule| {
            let mut substitutions = rule
                .parameters
                .iter()
                .zip(&actuals)
                .map(|(name, actual)| (name.clone(), context.normalize_key(actual)))
                .collect::<HashMap<_, _>>();
            substitutions.insert(rule.source_subject.clone(), subject.clone());
            substitutions.insert(rule.target_subject.clone(), subject.clone());
            context.normalize_fact(&substitute_fact(&rule.target, &substitutions))
        })
        .collect()
}

/// A value known to be one member of an equivalence class satisfies a requirement
/// that it be any other member of the same class, as long as the target member's
/// header parameters are all pinned — to matching actuals — by the known member.
/// This is the interchangeability declared by a top-level `Equivalent:` item.
fn equivalence_fact_implies_required(
    fact: &TypeFact,
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    if registry.equivalence_classes.is_empty() {
        return false;
    }
    // Both facts must speak about the same (or equivalent) value.
    if !keys_are_equivalent(fact_subject(fact), fact_subject(required), context, registry) {
        return false;
    }

    // Spec facts over equivalent targets (e.g. `x "in" (A \.set.intersect./ B)`
    // implying `x "in" (A \.cap./ B)`).
    if let (
        TypeFact::Spec {
            operator: op1,
            target: target1,
            ..
        },
        TypeFact::Spec {
            operator: op2,
            target: target2,
            ..
        },
    ) = (fact, required)
    {
        return op1 == op2 && keys_are_equivalent(target1, target2, context, registry);
    }

    // Membership facts over equivalent collections.
    if let (
        TypeFact::MemberOf { collection: c1, .. },
        TypeFact::MemberOf { collection: c2, .. },
    ) = (fact, required)
    {
        return keys_are_equivalent(c1, c2, context, registry);
    }

    let Some((from_signature, from_actuals)) = command_fact_signature_and_actuals(fact) else {
        return false;
    };
    let Some((to_signature, to_actuals)) = command_fact_signature_and_actuals(required) else {
        return false;
    };
    if from_signature == to_signature {
        // Same type signature, but possibly equivalent subjects or arguments
        // (e.g. `y is \element:of{A \.set.intersect./ B}` -> `y is \element:of{A \.cap./ B}`).
        return from_actuals.len() == to_actuals.len()
            && from_actuals
                .iter()
                .zip(&to_actuals)
                .all(|(left, right)| keys_are_equivalent(left, right, context, registry));
    }

    registry.equivalence_classes.iter().any(|class| {
        let (Some(from), Some(to)) = (class.member(&from_signature), class.member(&to_signature))
        else {
            return false;
        };
        if from.params.len() != from_actuals.len() || to.params.len() != to_actuals.len() {
            return false;
        }
        // Bind each header parameter to the actual the known member supplies, then
        // require the target member's actuals to agree under that binding. A target
        // parameter the known member does not mention leaves the target actual
        // unpinned, so the reduction is (soundly) not available.
        let bindings: HashMap<&str, String> = from
            .params
            .iter()
            .map(String::as_str)
            .zip(
                from_actuals
                    .iter()
                    .map(|actual| context.normalize_key(actual)),
            )
            .collect();
        to.params.iter().zip(&to_actuals).all(|(param, actual)| {
            bindings
                .get(param.as_str())
                .is_some_and(|bound| keys_are_equivalent(bound, actual, context, registry))
        })
    })
}

/// Whether two expression/value keys denote the same value directly or through
/// a registered `Equivalent:` class (handling both prefix `\cmd{...}` and infix
/// `A \.cmd./ B` defined values).
fn keys_are_equivalent(
    left: &str,
    right: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    let mut seen = HashSet::new();
    keys_are_equivalent_seen(left, right, context, registry, &mut seen)
}

fn keys_are_equivalent_seen(
    left: &str,
    right: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<(String, String)>,
) -> bool {
    let left = context.normalize_key(left);
    let right = context.normalize_key(right);
    if left == right {
        return true;
    }
    if registry.equivalence_classes.is_empty() {
        return false;
    }
    if !seen.insert((left.clone(), right.clone())) {
        return false;
    }
    let Some((left_sig, left_actuals)) = infix_command_signature_and_actuals_from_key(&left)
        .or_else(|| command_signature_and_actuals_from_key(&left))
    else {
        return false;
    };
    let Some((right_sig, right_actuals)) = infix_command_signature_and_actuals_from_key(&right)
        .or_else(|| command_signature_and_actuals_from_key(&right))
    else {
        return false;
    };
    if left_sig == right_sig {
        return left_actuals.len() == right_actuals.len()
            && left_actuals
                .iter()
                .zip(&right_actuals)
                .all(|(l, r)| keys_are_equivalent_seen(l, r, context, registry, seen));
    }
    registry.equivalence_classes.iter().any(|class| {
        let (Some(from), Some(to)) = (class.member(&left_sig), class.member(&right_sig)) else {
            return false;
        };
        if from.params.len() != left_actuals.len() || to.params.len() != right_actuals.len() {
            return false;
        }
        let bindings: HashMap<&str, String> = from
            .params
            .iter()
            .map(String::as_str)
            .zip(
                left_actuals
                    .iter()
                    .map(|actual| context.normalize_key(actual)),
            )
            .collect();
        to.params.iter().zip(&right_actuals).all(|(param, actual)| {
            bindings
                .get(param.as_str())
                .is_some_and(|bound| keys_are_equivalent_seen(bound, actual, context, registry, seen))
        })
    })
}

/// Maps `(from_signature, actuals)` to the ordered actuals of `target_signature`
/// when both belong to a shared `EquivalenceClass`.
fn equivalent_member_actuals(
    from_signature: &str,
    actuals: &[String],
    target_signature: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<Vec<String>> {
    for class in &registry.equivalence_classes {
        let (Some(from), Some(to)) = (
            class.member(from_signature),
            class.member(target_signature),
        ) else {
            continue;
        };
        if from.params.len() != actuals.len() {
            continue;
        }
        let bindings: HashMap<&str, String> = from
            .params
            .iter()
            .map(String::as_str)
            .zip(actuals.iter().map(|actual| context.normalize_key(actual)))
            .collect();
        if let Some(mapped) = to
            .params
            .iter()
            .map(|param| bindings.get(param.as_str()).cloned())
            .collect::<Option<Vec<_>>>()
        {
            return Some(mapped);
        }
    }
    None
}

/// Whether `signature` is a `Defines:`/`Realizes:` entry, or an `Equivalent:`
/// entry whose equivalence class groups `Defines:`/`Realizes:` members.
fn signature_is_defined_value(signature: &str, registry: &SignatureRegistry) -> bool {
    if signature_has_kind(signature, DefinitionKind::Defines, registry)
        || signature_has_kind(signature, DefinitionKind::Realizes, registry)
    {
        return true;
    }
    if !signature_has_kind(signature, DefinitionKind::Equivalent, registry) {
        return false;
    }
    registry.equivalence_classes.iter().any(|class| {
        class.member(signature).is_some()
            && class.members.iter().any(|member| {
                member.signature != signature
                    && (signature_has_kind(&member.signature, DefinitionKind::Defines, registry)
                        || signature_has_kind(
                            &member.signature,
                            DefinitionKind::Realizes,
                            registry,
                        ))
            })
    })
}

/// Maps `(signature, actuals)` to the `(member_signature, member_actuals)` pairs
/// of `Defines:`/`Realizes:` members in the same `EquivalenceClass`.
fn equivalent_defined_members(
    signature: &str,
    actuals: &[String],
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<(String, Vec<String>)> {
    let mut results = Vec::new();
    for class in &registry.equivalence_classes {
        let Some(from) = class.member(signature) else {
            continue;
        };
        if from.params.len() != actuals.len() {
            continue;
        }
        let bindings: HashMap<&str, String> = from
            .params
            .iter()
            .map(String::as_str)
            .zip(actuals.iter().map(|actual| context.normalize_key(actual)))
            .collect();
        for other in &class.members {
            if other.signature == signature {
                continue;
            }
            if !signature_has_kind(&other.signature, DefinitionKind::Defines, registry)
                && !signature_has_kind(&other.signature, DefinitionKind::Realizes, registry)
            {
                continue;
            }
            let Some(other_actuals) = other
                .params
                .iter()
                .map(|param| bindings.get(param.as_str()).cloned())
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            results.push((other.signature.clone(), other_actuals));
        }
    }
    results
}

/// Whether two distinct command signatures are members of a common equivalence
/// class (declared by some top-level `Equivalent:` item).
fn signatures_are_equivalent(left: &str, right: &str, registry: &SignatureRegistry) -> bool {
    left != right
        && registry
            .equivalence_classes
            .iter()
            .any(|class| class.member(left).is_some() && class.member(right).is_some())
}

fn cast_as_fact_implies_required(
    fact: &TypeFact,
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
    allow_viewable: bool,
) -> bool {
    let TypeFact::Is {
        subject, signature, ..
    } = fact
    else {
        return false;
    };
    let subject = context.normalize_key(subject);
    let Some(literal) = context.collection_literal(&subject) else {
        return false;
    };

    for rule in registry
        .cast_as_rules
        .iter()
        .filter(|rule| rule.owner_signature == *signature)
    {
        let mut substitutions = HashMap::from([
            (rule.owner_subject.clone(), subject.clone()),
            (rule.source_subject.clone(), subject.clone()),
        ]);
        let required_subject = context.normalize_key(fact_subject(required));
        if !bind_cast_expression_to_key(&rule.left, &required_subject, &mut substitutions, context)
        {
            continue;
        }
        if !bind_cast_expression_to_key(&rule.right, &required_subject, &mut substitutions, context)
        {
            continue;
        }

        for fact in facts_from_collection_literal_cast(literal, &substitutions, context) {
            if fact_implies_with_options(&fact, required, context, registry, seen, allow_viewable) {
                return true;
            }
        }
    }

    false
}

fn bind_cast_expression_to_key(
    pattern: &Expression,
    actual: &str,
    substitutions: &mut HashMap<String, String>,
    context: &TypeContext,
) -> bool {
    match &pattern.kind {
        ExpressionKind::Name(name) => bind_cast_name_to_key(name, actual, substitutions, context),
        ExpressionKind::FunctionCall { name, arguments } => {
            let Some((actual_name, actual_arguments)) = function_call_parts_from_key(actual) else {
                return false;
            };
            let pattern_name = context.normalize_key(&substitute_key(name, substitutions));
            if context.normalize_key(&actual_name) != pattern_name {
                return false;
            }
            if arguments.len() != actual_arguments.len() {
                return false;
            }
            arguments
                .iter()
                .zip(actual_arguments)
                .all(|(argument, actual)| {
                    bind_cast_expression_to_key(argument, &actual, substitutions, context)
                })
        }
        ExpressionKind::Tuple(elements) => {
            let Some(actual_arguments) = tuple_arguments_from_key(actual) else {
                return false;
            };
            if elements.len() != actual_arguments.len() {
                return false;
            }
            elements
                .iter()
                .zip(actual_arguments)
                .all(|(element, actual)| {
                    let TupleExpressionElement::Expression(expression) = element else {
                        return false;
                    };
                    bind_cast_expression_to_key(expression, &actual, substitutions, context)
                })
        }
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            bind_cast_expression_to_key(expression, actual, substitutions, context)
        }
        _ => {
            context.normalize_key(&substitute_key(&key_for_expression(pattern), substitutions))
                == context.normalize_key(actual)
        }
    }
}

fn bind_cast_name_to_key(
    name: &str,
    actual: &str,
    substitutions: &mut HashMap<String, String>,
    context: &TypeContext,
) -> bool {
    if let Some(bound) = substitutions.get(name) {
        return context.normalize_key(bound) == context.normalize_key(actual);
    }

    substitutions.insert(name.to_owned(), actual.to_owned());
    true
}

fn tuple_arguments_from_key(key: &str) -> Option<Vec<String>> {
    let key = key.trim();
    let inner = key.strip_prefix('(')?.strip_suffix(')')?;
    Some(split_key_arg_list(inner))
}

fn facts_from_collection_literal_cast(
    literal: &SetExpression,
    substitutions: &HashMap<String, String>,
    context: &TypeContext,
) -> Vec<TypeFact> {
    let mut child = context.clone();
    declare_set_target(&literal.target, &mut child);

    let mut result = Vec::new();
    for spec in &literal.specs {
        let Some(fact) = fact_from_expression_in_context(spec, &child) else {
            continue;
        };
        child.add_fact(fact.clone());
        result.push(child.normalize_fact(&substitute_fact(&fact, substitutions)));
    }
    result
}

fn reduce_extension_fact(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let implicit_refinement = implicit_refined_infix_spec_resolution(fact, context, registry);
    let (subject, signature, actuals) = match fact {
        TypeFact::Is {
            subject,
            ty,
            signature,
        } => (
            subject.clone(),
            signature.clone(),
            actuals_for_type_key(signature, ty).unwrap_or_default(),
        ),
        TypeFact::InfixSpec {
            subject,
            signature,
            args,
            target,
        } => {
            let mut actuals = Vec::with_capacity(args.len() + 2);
            actuals.push(subject.clone());
            actuals.extend(args.iter().cloned());
            actuals.push(target.clone());
            (subject.clone(), signature.clone(), actuals)
        }
        _ => return Vec::new(),
    };
    let mut result = implicit_refinement
        .iter()
        .flat_map(|resolution| {
            [
                resolution.base_fact.clone(),
                resolution.refined_type_fact.clone(),
            ]
        })
        .collect::<Vec<_>>();
    result.extend(
        registry
            .extension_rules
            .iter()
            .filter(|rule| rule.subtype_signature == signature.as_str())
            .map(|rule| {
                let mut substitutions = rule
                    .parameters
                    .iter()
                    .zip(&actuals)
                    .map(|(name, actual)| (name.clone(), context.normalize_key(actual)))
                    .collect::<HashMap<_, _>>();
                substitutions.insert(rule.subject.clone(), subject.clone());
                context.normalize_fact(&substitute_fact(&rule.target, &substitutions))
            }),
    );
    result
}

/// Resolves an undeclared refined spec-infix fact through the type extended by
/// its declared base operator. For example, if `\:subset:/` extends `\set` and
/// `\nonempty::set` is a declared refinement, then
/// `A \:nonempty::subset:/ B` implicitly denotes both `A \:subset:/ B` and
/// `A is \nonempty::set`.
fn implicit_refined_infix_spec_resolution(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<ImplicitRefinedInfixSpecResolution> {
    let TypeFact::InfixSpec {
        subject,
        signature,
        args,
        target,
    } = fact
    else {
        return Vec::new();
    };
    if registry.definitions.contains_key(signature) {
        return Vec::new();
    }

    let Some((refinement_prefix, base_signature)) = split_refined_infix_spec_signature(signature)
    else {
        return Vec::new();
    };
    let Some(base_definition) = registry.definitions.get(&base_signature) else {
        return Vec::new();
    };
    if base_definition.kind != DefinitionKind::Declares {
        return Vec::new();
    }
    let Some(base_info) = registry.type_infos.get(&base_signature) else {
        return Vec::new();
    };

    let mut full_actuals = Vec::with_capacity(args.len() + 2);
    full_actuals.push(context.normalize_key(subject));
    full_actuals.extend(args.iter().map(|arg| context.normalize_key(arg)));
    full_actuals.push(context.normalize_key(target));
    let Some(refinement_actual_count) = full_actuals.len().checked_sub(base_info.parameters.len())
    else {
        return Vec::new();
    };
    if refinement_actual_count > args.len() {
        return Vec::new();
    }

    let refinement_actuals = full_actuals[1..1 + refinement_actual_count].to_vec();
    let mut base_actuals = Vec::with_capacity(base_info.parameters.len());
    base_actuals.push(full_actuals[0].clone());
    base_actuals.extend_from_slice(&full_actuals[1 + refinement_actual_count..]);
    let base_fact = TypeFact::InfixSpec {
        subject: subject.clone(),
        signature: base_signature.clone(),
        args: args[refinement_actual_count..].to_vec(),
        target: target.clone(),
    };

    let mut results = Vec::new();
    let mut visited = HashSet::new();
    visited.insert(base_signature.clone());
    let mut queue = VecDeque::new();
    for rule in registry
        .extension_rules
        .iter()
        .filter(|rule| rule.subtype_signature == base_signature)
    {
        let mut substitutions = base_info
            .parameters
            .iter()
            .zip(&base_actuals)
            .map(|(name, actual)| (name.clone(), actual.clone()))
            .collect::<HashMap<_, _>>();
        substitutions.insert(rule.subject.clone(), context.normalize_key(subject));
        let extended = context.normalize_fact(&substitute_fact(&rule.target, &substitutions));
        match extended {
            TypeFact::Is { ty, signature, .. } => {
                if visited.insert(signature.clone()) {
                    queue.push_back((ty, signature));
                }
            }
            TypeFact::RefinedIs {
                base_ty,
                base_signature,
                ..
            } => {
                if visited.insert(base_signature.clone()) {
                    queue.push_back((base_ty, base_signature));
                }
            }
            _ => {}
        }
    }

    while let Some((base_ty, base_type_signature)) = queue.pop_front() {
        let Some(base_body) = base_type_signature.strip_prefix('\\') else {
            continue;
        };
        let refined_type_signature = format!("\\{refinement_prefix}::{base_body}");
        if let Some(refined_definition) = registry.definitions.get(&refined_type_signature)
            && refined_definition.kind == DefinitionKind::Refines
            && let Some(refined_info) = registry.type_infos.get(&refined_type_signature)
            && let Some(parent_actuals) = actuals_for_type_key(&base_type_signature, &base_ty)
        {
            let mut refined_type_actuals = refinement_actuals.clone();
            refined_type_actuals.extend(parent_actuals);
            if refined_type_actuals.len() == refined_info.parameters.len() {
                let refined_substitutions = refined_info
                    .parameters
                    .iter()
                    .zip(&refined_type_actuals)
                    .map(|(name, actual)| (name.clone(), actual.clone()))
                    .collect::<HashMap<_, _>>();
                let refined_ty = context.normalize_key(&substitute_key(
                    &refined_info.type_key,
                    &refined_substitutions,
                ));
                results.push(ImplicitRefinedInfixSpecResolution {
                    base_signature: base_signature.clone(),
                    base_actuals: base_actuals.clone(),
                    refined_type_signature: refined_type_signature.clone(),
                    refined_type_actuals,
                    base_fact: base_fact.clone(),
                    refined_type_fact: TypeFact::RefinedIs {
                        subject: subject.clone(),
                        ty: refined_ty,
                        signature: refined_type_signature,
                        base_ty,
                        base_signature: base_type_signature,
                    },
                });
                continue;
            }
        }

        let probe = TypeFact::Is {
            subject: subject.clone(),
            ty: base_ty,
            signature: base_type_signature,
        };
        for parent in reduce_extension_fact(&probe, context, registry) {
            match parent {
                TypeFact::Is { ty, signature, .. } => {
                    if visited.insert(signature.clone()) {
                        queue.push_back((ty, signature));
                    }
                }
                TypeFact::RefinedIs {
                    base_ty,
                    base_signature,
                    ..
                } => {
                    if visited.insert(base_signature.clone()) {
                        queue.push_back((base_ty, base_signature));
                    }
                }
                _ => {}
            }
        }
    }

    results
}

fn split_refined_infix_spec_signature(signature: &str) -> Option<(String, String)> {
    let body = signature.strip_prefix("\\:")?.strip_suffix(":/")?;
    let segments = split_refined_key(&format!("\\{body}"))?;
    let (base, refinements) = segments.split_last()?;
    if refinements.is_empty() {
        return None;
    }
    Some((refinements.join("::"), format!("\\:{base}:/")))
}

fn reduce_refined_fact(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    reduce_refined_fact_with_options(fact, context, registry, true)
}

fn reduce_refined_fact_with_options(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_viewable: bool,
) -> Vec<TypeFact> {
    let fact = context.normalize_fact(fact);
    let TypeFact::RefinedIs {
        subject,
        ty,
        signature,
        base_ty,
        base_signature,
    } = &fact
    else {
        return Vec::new();
    };

    let mut result = vec![TypeFact::Is {
        subject: subject.clone(),
        ty: base_ty.clone(),
        signature: base_signature.clone(),
    }];

    result.extend(refined_part_facts(
        subject,
        &ty,
        &signature,
        base_ty,
        base_signature,
    ));
    result.extend(resolve_inherited_refined_facts(&fact, context, registry));
    result.extend(reduce_refinement_extension_fact(
        subject,
        &ty,
        &signature,
        base_ty,
        base_signature,
        context,
        registry,
        allow_viewable,
    ));
    result
}

/// Resolves an undeclared subtype refinement fact (such as
/// `Fc is \(nonempty)::set.of.sets` where `\set.of.sets` extends `\set` and
/// `\(nonempty)::set` is a declared `Refines:`) to the closest matching
/// supertype refinement fact(s) (`Fc is \(nonempty)::set`).
fn resolve_inherited_refined_facts(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let TypeFact::RefinedIs {
        subject,
        ty,
        signature,
        base_ty,
        base_signature,
    } = fact
    else {
        return Vec::new();
    };
    if registry.definitions.contains_key(signature) {
        return Vec::new();
    }
    let (Some(signature_segments), Some(ty_segments)) =
        (split_refined_key(signature), split_refined_key(ty))
    else {
        return Vec::new();
    };
    if signature_segments.len() != ty_segments.len() || signature_segments.len() < 2 {
        return Vec::new();
    }
    let last = signature_segments.len() - 1;
    let sig_prefix = signature_segments[..last].join("::");
    let ty_prefix = ty_segments[..last].join("::");

    let mut result = Vec::new();
    let mut visited = HashSet::new();
    visited.insert(base_signature.clone());
    let mut queue = VecDeque::new();
    queue.push_back((base_ty.clone(), base_signature.clone()));

    while let Some((cur_ty, cur_sig)) = queue.pop_front() {
        // Also check the bare head of a tailed base signature (e.g. `\function`
        // for `\function:on:to`) when a refinement was declared on the bare head.
        if !cur_sig.starts_with("\\:")
            && let Some((head, _)) = cur_sig.split_once(':')
            && visited.insert(head.to_owned())
        {
            if let Some(head_body) = head.strip_prefix('\\') {
                let candidate_sig = format!("\\{sig_prefix}::{head_body}");
                if registry
                    .definitions
                    .get(&candidate_sig)
                    .is_some_and(|entry| entry.kind == DefinitionKind::Refines)
                {
                    result.push(TypeFact::RefinedIs {
                        subject: subject.clone(),
                        ty: format!("\\{ty_prefix}::{head_body}"),
                        signature: candidate_sig,
                        base_ty: head.to_owned(),
                        base_signature: head.to_owned(),
                    });
                } else {
                    queue.push_back((head.to_owned(), head.to_owned()));
                }
            }
        }

        let probe = TypeFact::Is {
            subject: subject.clone(),
            ty: cur_ty,
            signature: cur_sig,
        };
        for parent in reduce_extension_fact(&probe, context, registry) {
            let (parent_ty, parent_sig) = match parent {
                TypeFact::Is { ty, signature, .. } => (ty, signature),
                TypeFact::RefinedIs {
                    base_ty,
                    base_signature,
                    ..
                } => (base_ty, base_signature),
                _ => continue,
            };
            if !visited.insert(parent_sig.clone()) {
                continue;
            }
            let (Some(parent_sig_body), Some(parent_ty_body)) =
                (parent_sig.strip_prefix('\\'), parent_ty.strip_prefix('\\'))
            else {
                continue;
            };
            let candidate_sig = format!("\\{sig_prefix}::{parent_sig_body}");
            if registry
                .definitions
                .get(&candidate_sig)
                .is_some_and(|entry| entry.kind == DefinitionKind::Refines)
            {
                result.push(TypeFact::RefinedIs {
                    subject: subject.clone(),
                    ty: format!("\\{ty_prefix}::{parent_ty_body}"),
                    signature: candidate_sig,
                    base_ty: parent_ty,
                    base_signature: parent_sig,
                });
            } else {
                queue.push_back((parent_ty, parent_sig));
            }
        }
    }

    result
}

fn refined_part_facts(
    subject: &str,
    ty: &str,
    signature: &str,
    base_ty: &str,
    base_signature: &str,
) -> Vec<TypeFact> {
    let (Some(signature_segments), Some(ty_segments)) =
        (split_refined_key(signature), split_refined_key(ty))
    else {
        return Vec::new();
    };
    if signature_segments.len() != ty_segments.len() || signature_segments.len() < 3 {
        return Vec::new();
    }

    let mut result = Vec::new();
    let last = signature_segments.len() - 1;
    for part_index in 0..last {
        let candidate_signature = format!(
            "\\{}::{}",
            signature_segments[part_index], signature_segments[last]
        );
        if candidate_signature == signature {
            continue;
        }

        result.push(TypeFact::RefinedIs {
            subject: subject.to_owned(),
            ty: format!("\\{}::{}", ty_segments[part_index], ty_segments[last]),
            signature: candidate_signature,
            base_ty: base_ty.to_owned(),
            base_signature: base_signature.to_owned(),
        });
    }
    result
}

fn reduce_refinement_extension_fact(
    subject: &str,
    ty: &str,
    signature: &str,
    base_ty: &str,
    base_signature: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_viewable: bool,
) -> Vec<TypeFact> {
    let actuals = actuals_for_refined_type_key(signature, ty).unwrap_or_default();
    registry
        .refinement_extension_rules
        .iter()
        .filter(|rule| {
            refinement_extension_rule_matches(
                signature,
                base_ty,
                base_signature,
                rule,
                context,
                registry,
                allow_viewable,
            )
        })
        .map(|rule| {
            let mut substitutions = rule
                .parameters
                .iter()
                .zip(&actuals)
                .map(|(name, actual)| (name.clone(), context.normalize_key(actual)))
                .collect::<HashMap<_, _>>();
            substitutions.insert(rule.subject.clone(), subject.to_owned());
            refinement_extension_target_fact(
                &rule.target,
                base_ty,
                base_signature,
                &substitutions,
                context,
            )
        })
        .collect()
}

fn refinement_extension_rule_matches(
    signature: &str,
    base_ty: &str,
    base_signature: &str,
    rule: &RefinementExtensionRule,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_viewable: bool,
) -> bool {
    if rule.subtype_signature == signature {
        return true;
    }

    let (Some(fact_segments), Some(rule_segments)) = (
        split_refined_key(signature),
        split_refined_key(&rule.subtype_signature),
    ) else {
        return false;
    };
    if fact_segments.len() < 2 || rule_segments.len() < 2 {
        return false;
    }
    if fact_segments[..fact_segments.len() - 1] != rule_segments[..rule_segments.len() - 1] {
        return false;
    }

    let rule_base_signature = format!("\\{}", rule_segments.last().unwrap());
    if base_signature == rule_base_signature {
        return true;
    }

    let base_fact = TypeFact::Is {
        subject: "#".to_owned(),
        ty: base_ty.to_owned(),
        signature: base_signature.to_owned(),
    };
    let required = TypeFact::Is {
        subject: "#".to_owned(),
        ty: rule_base_signature.clone(),
        signature: rule_base_signature,
    };
    let mut seen = HashSet::new();
    fact_implies_with_options(
        &base_fact,
        &required,
        context,
        registry,
        &mut seen,
        allow_viewable,
    )
}

fn refinement_extension_target_fact(
    target: &RefinementExtensionTarget,
    base_ty: &str,
    base_signature: &str,
    substitutions: &HashMap<String, String>,
    context: &TypeContext,
) -> TypeFact {
    match target {
        RefinementExtensionTarget::Fact(fact) => {
            context.normalize_fact(&substitute_fact(fact, substitutions))
        }
        RefinementExtensionTarget::DynamicRefinedIs { subject, command } => {
            let subject = substitute_key(subject, substitutions);
            TypeFact::RefinedIs {
                subject: context.normalize_key(&subject),
                ty: context.normalize_key(&substitute_key(
                    &key_for_refined_command_with_tail(command, base_ty.trim_start_matches('\\')),
                    substitutions,
                )),
                signature: refined_command_signature_with_tail(
                    command,
                    base_signature.trim_start_matches('\\'),
                ),
                base_ty: context.normalize_key(base_ty),
                base_signature: base_signature.to_owned(),
            }
        }
    }
}

fn reduce_spec_fact(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
) -> Vec<TypeFact> {
    let fact = context.normalize_fact(fact);
    if !seen.insert(fact.clone()) {
        return Vec::new();
    }

    let TypeFact::Spec {
        subject,
        operator,
        target,
    } = &fact
    else {
        seen.remove(&fact);
        return Vec::new();
    };

    let mut result = Vec::new();
    let mut produced = HashSet::new();
    for rule in &registry.spec_rules {
        if &rule.operator != operator {
            continue;
        }

        if !spec_rule_applies_to_target_seen(rule, target, context, registry, seen) {
            continue;
        }

        if rule.source_requires_literal
            && !collection_is_literal_or_has_body(target, context, registry)
        {
            continue;
        }

        for next in spec_rule_direct_targets(rule, subject, target, context, registry) {
            if !produced.insert(next.clone()) {
                continue;
            }
            result.push(next.clone());
            if matches!(next, TypeFact::Spec { .. } | TypeFact::MemberOf { .. }) {
                for reduced in reduce_spec_or_member_fact(&next, context, registry, seen) {
                    if produced.insert(reduced.clone()) {
                        result.push(reduced);
                    }
                }
            }
        }
    }

    seen.remove(&fact);
    result
}

fn spec_rule_applies_to_target(
    rule: &SpecOperatorRule,
    target: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    let mut spec_seen = HashSet::new();
    spec_rule_applies_to_target_seen(rule, target, context, registry, &mut spec_seen)
}

fn spec_rule_applies_to_target_seen(
    rule: &SpecOperatorRule,
    target: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    spec_seen: &mut HashSet<TypeFact>,
) -> bool {
    if !rule.owner_is_defined_value {
        return has_type_signature_with_options_seen(
            target,
            &rule.owner_signature,
            context,
            registry,
            true,
            spec_seen,
        );
    }

    let target = context.normalize_key(target);
    infix_command_signature_and_actuals_from_key(&target)
        .or_else(|| command_signature_and_actuals_from_key(&target))
        .is_some_and(|(signature, _)| {
            signature == rule.owner_signature
                || signatures_are_equivalent(&signature, &rule.owner_signature, registry)
        })
}

fn reduce_spec_or_member_fact(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
) -> Vec<TypeFact> {
    match fact {
        TypeFact::Spec { .. } => reduce_spec_fact(fact, context, registry, seen),
        TypeFact::MemberOf { .. } => reduce_member_of_fact(fact, context, registry, seen),
        _ => Vec::new(),
    }
}

fn reduce_member_of_fact(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
) -> Vec<TypeFact> {
    let fact = context.normalize_fact(fact);
    if !seen.insert(fact.clone()) {
        return Vec::new();
    }

    let TypeFact::MemberOf {
        subject,
        collection,
    } = &fact
    else {
        seen.remove(&fact);
        return Vec::new();
    };

    let result = if let Some(literal) = context.collection_literal(collection) {
        let facts = facts_from_collection_literal_membership(subject, literal, context);
        if !facts.is_empty() {
            facts
        } else {
            let body_facts =
                facts_from_collection_body_membership(subject, collection, context, registry);
            if !body_facts.is_empty() {
                body_facts
            } else if collection_has_registered_collection_type_seen(
                collection, context, registry, seen,
            ) {
                vec![anything_type_fact(subject)]
            } else {
                Vec::new()
            }
        }
    } else {
        // Membership in a use of a set-defining command (`y "in" \set:where{_ is \real}`,
        // `y "in" \set:of{\real}`): instantiate the stored body with the call's actual
        // arguments and derive the member's element facts. Gated on a registered body,
        // so abstract set variables and body-less collection types stay opaque below.
        let body_facts =
            facts_from_collection_body_membership(subject, collection, context, registry);
        if !body_facts.is_empty() {
            body_facts
        } else if collection_has_registered_collection_type_seen(
            collection, context, registry, seen,
        ) {
            vec![anything_type_fact(subject)]
        } else {
            Vec::new()
        }
    };

    seen.remove(&fact);
    result
}

fn facts_from_collection_body_membership(
    subject: &str,
    collection: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let Some(instantiated) = instantiated_collection_body(collection, context, registry) else {
        return Vec::new();
    };
    facts_from_collection_literal_membership(subject, &instantiated, context)
}

fn instantiated_collection_body(
    collection: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<SetExpression> {
    let Some((signature, actuals, is_direct)) =
        collection_body_signature_and_actuals(collection, context, registry)
    else {
        return None;
    };
    let Some(body) = registry.collection_bodies.get(&signature) else {
        return None;
    };
    let Some(info) = registry.type_infos.get(&signature) else {
        return None;
    };

    let actual_arg_groups = if is_direct {
        actual_arg_groups_for_key(collection)
    } else {
        None
    };
    let (key_substitutions, _) =
        command_parameter_substitutions(info, &actuals, actual_arg_groups.as_deref(), context);
    let mut substitutions = HashMap::new();
    for (parameter, actual) in key_substitutions {
        if let Ok(expression) = crate::frontend::formulation::parse_expression(&actual) {
            substitutions.insert(parameter, expression);
        }
    }

    Some(substitute_set_expression(body, &substitutions))
}

fn collection_is_literal_or_has_body(
    collection: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    if context.collection_literal(collection).is_some() {
        return true;
    }
    collection_body_signature_and_actuals(collection, context, registry).is_some()
}

fn collection_body_signature_and_actuals(
    collection: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<(String, Vec<String>, bool)> {
    let collection = context.normalize_key(collection);
    // Try infix first: the ordinary command-key parser can otherwise consume an
    // entire infix expression as though it were one command signature.
    let candidates = infix_command_signature_and_actuals_from_key(&collection)
        .into_iter()
        .chain(command_signature_and_actuals_from_key(&collection))
        .collect::<Vec<_>>();
    for (signature, actuals) in &candidates {
        if registry.collection_bodies.contains_key(signature) {
            return Some((signature.clone(), actuals.clone(), true));
        }
    }
    for (signature, actuals) in candidates {
        if signature_has_kind(&signature, DefinitionKind::Equivalent, registry) {
            for (member_sig, member_actuals) in
                equivalent_defined_members(&signature, &actuals, context, registry)
            {
                if registry.collection_bodies.contains_key(&member_sig) {
                    return Some((member_sig, member_actuals, false));
                }
            }
        }
    }
    None
}

fn facts_from_collection_literal_membership(
    subject: &str,
    literal: &SetExpression,
    context: &TypeContext,
) -> Vec<TypeFact> {
    // Bind a produced tuple/function pattern component-wise. For example,
    // `(n, m) "in" { (a_, b_) : a_ "in" A; b_ "in" B }` establishes
    // `n "in" A` and `m "in" B`, not merely a fact about the tuple as a whole.
    let mut substitutions = HashMap::new();
    if !bind_set_target_to_key(&literal.target, subject, &mut substitutions, context) {
        return Vec::new();
    }

    let mut child = context.clone();
    declare_set_target(&literal.target, &mut child);

    let mut result = Vec::new();
    for spec in &literal.specs {
        let Some(fact) = fact_from_expression_in_context(spec, &child) else {
            continue;
        };
        child.add_fact(fact.clone());
        if substitutions
            .keys()
            .any(|name| key_mentions_name(fact_subject(&fact), name))
        {
            result.push(child.normalize_fact(&substitute_fact(&fact, &substitutions)));
        }
    }
    result.extend(facts_from_collection_literal_predicate(
        literal,
        &child,
        &substitutions,
    ));
    result
}

fn facts_from_collection_literal_predicate(
    literal: &SetExpression,
    context: &TypeContext,
    substitutions: &HashMap<String, String>,
) -> Vec<TypeFact> {
    let Some(SetPredicate::Expression(predicate)) = &literal.predicate else {
        return Vec::new();
    };
    let Some(fact) = fact_from_expression_in_context(predicate, context) else {
        return Vec::new();
    };
    vec![context.normalize_fact(&substitute_fact(&fact, substitutions))]
}

fn bind_set_target_to_key(
    target: &SetTarget,
    actual: &str,
    substitutions: &mut HashMap<String, String>,
    context: &TypeContext,
) -> bool {
    match &target.kind {
        SetTargetKind::Name(name) => bind_cast_name_to_key(name, actual, substitutions, context),
        SetTargetKind::PlaceholderForm(form) => match &form.kind {
            PlaceholderFormKind::Placeholder(placeholder) => {
                bind_cast_name_to_key(&placeholder.name, actual, substitutions, context)
            }
            PlaceholderFormKind::Variadic(parameter) => {
                bind_cast_name_to_key(&parameter.name, actual, substitutions, context)
            }
            PlaceholderFormKind::Function {
                placeholder,
                arguments,
            } => {
                let Some((actual_name, actual_arguments)) = function_call_parts_from_key(actual)
                else {
                    return false;
                };
                arguments.len() == actual_arguments.len()
                    && bind_cast_name_to_key(
                        &placeholder.name,
                        &actual_name,
                        substitutions,
                        context,
                    )
                    && arguments
                        .iter()
                        .zip(actual_arguments)
                        .all(|(argument, actual_argument)| {
                            bind_cast_name_to_key(
                                &argument.name,
                                &actual_argument,
                                substitutions,
                                context,
                            )
                        })
            }
        },
        SetTargetKind::Expression { expression, .. } => bind_cast_name_to_key(
            &key_for_expression(expression),
            actual,
            substitutions,
            context,
        ),
        SetTargetKind::Alias { name, target } | SetTargetKind::Introduction { name, target } => {
            bind_cast_name_to_key(name, actual, substitutions, context)
                && bind_set_target_to_key(target, actual, substitutions, context)
        }
        SetTargetKind::Function { name, arguments } => {
            let Some((actual_name, actual_arguments)) = function_call_parts_from_key(actual) else {
                return false;
            };
            arguments.len() == actual_arguments.len()
                && bind_cast_name_to_key(name, &actual_name, substitutions, context)
                && arguments
                    .iter()
                    .zip(actual_arguments)
                    .all(|(argument, actual_argument)| {
                        bind_set_target_to_key(argument, &actual_argument, substitutions, context)
                    })
        }
        SetTargetKind::Tuple(elements) => {
            let Some(actual_arguments) = tuple_arguments_from_key(actual) else {
                return false;
            };
            elements.len() == actual_arguments.len()
                && elements
                    .iter()
                    .zip(actual_arguments)
                    .all(|(element, actual_argument)| match element {
                        SetTargetElement::Target(target) => {
                            bind_set_target_to_key(target, &actual_argument, substitutions, context)
                        }
                        SetTargetElement::Operator(operator) => {
                            context.normalize_key(&operator.text)
                                == context.normalize_key(&actual_argument)
                        }
                    })
        }
    }
}

fn collection_has_registered_collection_type_seen(
    collection: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    spec_seen: &mut HashSet<TypeFact>,
) -> bool {
    registry.collection_type_signatures.iter().any(|signature| {
        has_type_signature_with_options_seen(collection, signature, context, registry, false, spec_seen)
    })
}

fn anything_type_fact(subject: &str) -> TypeFact {
    TypeFact::Is {
        subject: subject.to_owned(),
        ty: BUILTIN_ANYTHING_SIGNATURE.to_owned(),
        signature: BUILTIN_ANYTHING_SIGNATURE.to_owned(),
    }
}

fn defined_output_facts_for_key(
    key: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let mut visited = HashSet::new();
    defined_output_facts_for_key_guarded(key, context, registry, &mut visited)
}

fn defined_output_facts_for_key_guarded(
    key: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    visited: &mut HashSet<String>,
) -> Vec<TypeFact> {
    let key = context.normalize_key(key);
    let mut result = Vec::new();

    if let Some((signature, actuals)) = command_signature_and_actuals_from_key(&key) {
        result.extend(defined_output_facts_for_signature_guarded(
            &signature, &actuals, &key, context, registry, visited,
        ));
    }

    if let Some((signature, actuals)) = infix_command_signature_and_actuals_from_key(&key) {
        result.extend(defined_output_facts_for_signature_guarded(
            &signature, &actuals, &key, context, registry, visited,
        ));
    }

    if let Some(facts) = direct_component_facts_for_key(&key, context, registry) {
        result.extend(facts);
    }

    result
}

fn direct_component_facts_for_key(
    key: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<Vec<TypeFact>> {
    let (owner_key, component_name) = key.rsplit_once("..")?;
    let component_name = unstropped_name(component_name);
    let (signature, actuals) = infix_command_signature_and_actuals_from_key(owner_key)
        .or_else(|| command_signature_and_actuals_from_key(owner_key))?;
    let (resolved_sig, resolved_actuals, actual_arg_groups) =
        if signature_has_kind(&signature, DefinitionKind::Equivalent, registry) {
            let (member_sig, member_actuals) =
                equivalent_defined_members(&signature, &actuals, context, registry)
                    .into_iter()
                    .find(|(member_sig, _)| {
                        registry.type_infos.get(member_sig).is_some_and(|info| {
                            info.component_types
                                .iter()
                                .any(|fact| unstropped_name(fact_subject(fact)) == component_name)
                        })
                    })?;
            (member_sig, member_actuals, None)
        } else {
            (signature, actuals, actual_arg_groups_for_key(owner_key))
        };
    let info = registry.type_infos.get(&resolved_sig)?;
    if !info
        .component_types
        .iter()
        .any(|fact| unstropped_name(fact_subject(fact)) == component_name)
    {
        return None;
    }

    let (mut substitutions, variadic_actuals) = command_parameter_substitutions(
        info,
        &resolved_actuals,
        actual_arg_groups.as_deref(),
        context,
    );
    if let Some(owner_subject) = info.described.as_ref().or(info.defined_subject.as_ref()) {
        substitutions.insert(owner_subject.clone(), owner_key.to_owned());
    }
    for fact in &info.component_types {
        let component = fact_subject(fact);
        substitutions.insert(
            component.to_owned(),
            direct_component_key(owner_key, component),
        );
    }

    let mut result = Vec::new();
    for fact in &info.component_types {
        if unstropped_name(fact_subject(fact)) == component_name {
            for instantiated in instantiate_variadic_fact(
                fact,
                &substitutions,
                &info.variadic_parameters,
                &variadic_actuals,
            ) {
                result.push(context.normalize_fact(&instantiated));
            }
        }
    }
    for (left, right) in &info.substitutions {
        let substituted_right = substitute_key(right, &substitutions);
        if unstropped_name(left) == component_name {
            for fact in defined_output_facts_for_key(&substituted_right, context, registry) {
                let sub_map = HashMap::from([(fact_subject(&fact).to_string(), key.to_string())]);
                result.push(context.normalize_fact(&substitute_fact(&fact, &sub_map)));
            }
        }
    }

    Some(result)
}

fn defined_output_facts_for_signature(
    signature: &str,
    actuals: &[String],
    key: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let mut visited = HashSet::new();
    defined_output_facts_for_signature_guarded(
        signature,
        actuals,
        key,
        context,
        registry,
        &mut visited,
    )
}

fn defined_output_facts_for_signature_guarded(
    signature: &str,
    actuals: &[String],
    key: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    visited: &mut HashSet<String>,
) -> Vec<TypeFact> {
    defined_output_facts_for_signature_guarded_inner(
        signature,
        actuals,
        key,
        actual_arg_groups_for_key(key),
        context,
        registry,
        visited,
    )
}

fn defined_output_facts_for_signature_guarded_inner(
    signature: &str,
    actuals: &[String],
    key: &str,
    actual_arg_groups: Option<Vec<ArgGroupShape>>,
    context: &TypeContext,
    registry: &SignatureRegistry,
    visited: &mut HashSet<String>,
) -> Vec<TypeFact> {
    if !visited.insert(signature.to_owned()) {
        return Vec::new();
    }
    let Some(info) = registry.type_infos.get(signature) else {
        return Vec::new();
    };
    if info.outputs.is_empty() && info.defined_value.is_none() {
        if signature_has_kind(signature, DefinitionKind::Equivalent, registry) {
            let mut result = Vec::new();
            for (member_sig, member_actuals) in
                equivalent_defined_members(signature, actuals, context, registry)
            {
                for fact in defined_output_facts_for_signature_guarded_inner(
                    &member_sig,
                    &member_actuals,
                    key,
                    None,
                    context,
                    registry,
                    visited,
                ) {
                    if !result.contains(&fact) {
                        result.push(fact);
                    }
                }
            }
            return result;
        }
        return Vec::new();
    }

    let (mut base_substitutions, variadic_actuals) =
        command_parameter_substitutions(info, actuals, actual_arg_groups.as_deref(), context);
    let initial_holes = collect_unbound_holes(info, &base_substitutions);
    if !initial_holes.is_empty() {
        let _ = solve_command_holes(
            info,
            &initial_holes,
            &mut base_substitutions,
            context,
            registry,
            false,
        );
    }
    for (index, name) in info.hidden_parameters.iter().enumerate() {
        base_substitutions
            .entry(name.clone())
            .or_insert_with(|| "#".repeat(index + 1));
    }

    let mut output_context = context.clone();
    for (left, right) in &info.substitutions {
        output_context.add_substitution(
            substitute_key(left, &base_substitutions),
            substitute_key(right, &base_substitutions),
        );
    }

    let mut result: Vec<TypeFact> = info
        .outputs
        .iter()
        .flat_map(|output| {
            let mut substitutions = base_substitutions.clone();
            substitutions.insert(fact_subject(output).to_owned(), key.to_owned());
            instantiate_variadic_fact(
                output,
                &substitutions,
                &info.variadic_parameters,
                &variadic_actuals,
            )
            .into_iter()
            .map(|fact| output_context.normalize_fact(&fact))
        })
        .collect();

    if result.is_empty()
        && let Some(defined_value) = &info.defined_value
    {
        let instantiated_value =
            output_context.normalize_key(&substitute_key(defined_value, &base_substitutions));
        for fact in defined_output_facts_for_key_guarded(
            &instantiated_value,
            &output_context,
            registry,
            visited,
        ) {
            let sub_map = HashMap::from([(fact_subject(&fact).to_owned(), key.to_owned())]);
            result.push(output_context.normalize_fact(&substitute_fact(&fact, &sub_map)));
        }
    }

    result
}

fn actual_arg_groups_for_key(key: &str) -> Option<Vec<ArgGroupShape>> {
    let expression = crate::frontend::formulation::parse_expression(key).ok()?;
    match expression.kind {
        ExpressionKind::Command(command) => Some(shape_for_command_expression(&command).arg_groups),
        ExpressionKind::InfixCommand { command, .. } => {
            Some(shape_for_infix_command(&command).arg_groups)
        }
        ExpressionKind::InfixSpecStatement { spec, .. } => {
            Some(shape_for_infix_spec(&spec).arg_groups)
        }
        _ => None,
    }
}

fn command_signature_and_actuals_from_key(key: &str) -> Option<(String, Vec<String>)> {
    let signature = command_signature_from_key(key)?;
    let actuals = actuals_for_type_key(&signature, key)?;
    Some((signature, actuals))
}

fn infix_command_signature_and_actuals_from_key(key: &str) -> Option<(String, Vec<String>)> {
    let mut search_start = 0;

    while search_start < key.len() {
        let relative_start = key[search_start..].find("\\.")?;
        let start = search_start + relative_start;
        if !key_is_top_level_at(key, start) {
            search_start = start + "\\.".len();
            continue;
        }

        let end = find_infix_command_key_end(key, start)?;
        let left = key[..start].trim();
        let right = key[end..].trim();
        if left.is_empty() || right.is_empty() {
            return None;
        }

        let segment = &key[start..end];
        let signature = infix_command_signature_from_key_segment(segment)?;
        let mut actuals = Vec::new();
        actuals.push(left.to_owned());
        actuals.extend(actuals_for_infix_command_key_segment(&signature, segment)?);
        actuals.push(right.to_owned());
        return Some((signature, actuals));
    }

    None
}

fn actuals_for_infix_command_key_segment(signature: &str, segment: &str) -> Option<Vec<String>> {
    let signature_body = signature.strip_prefix("\\.")?.strip_suffix("./")?;
    let mut rest = segment.strip_prefix("\\.")?.strip_suffix("./")?;
    let mut actuals = Vec::new();
    let parts = signature_body.split(':').collect::<Vec<_>>();
    let first = parts.first()?;

    rest = rest.strip_prefix(first)?;
    collect_adjacent_key_args(&mut rest, &mut actuals)?;

    for part in parts.iter().skip(1) {
        rest = rest.strip_prefix(':')?;
        rest = rest.strip_prefix(part)?;
        collect_adjacent_key_args(&mut rest, &mut actuals)?;
    }

    rest.is_empty().then_some(actuals)
}

fn has_type_signature(
    subject: &str,
    signature: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    has_type_signature_with_options(subject, signature, context, registry, false)
}

fn has_type_signature_with_options(
    subject: &str,
    signature: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_viewable: bool,
) -> bool {
    let mut spec_seen = HashSet::new();
    has_type_signature_with_options_seen(
        subject,
        signature,
        context,
        registry,
        allow_viewable,
        &mut spec_seen,
    )
}

fn has_type_signature_with_options_seen(
    subject: &str,
    signature: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    allow_viewable: bool,
    spec_seen: &mut HashSet<TypeFact>,
) -> bool {
    let subject = context.normalize_key(subject);
    let mut seen = HashSet::new();
    context.facts.iter().any(|fact| {
        fact_has_type_signature(
            fact,
            &subject,
            signature,
            context,
            registry,
            &mut seen,
            allow_viewable,
            spec_seen,
        )
    }) || defined_output_facts_for_key(&subject, context, registry)
        .iter()
        .any(|fact| {
            fact_has_type_signature(
                fact,
                &subject,
                signature,
                context,
                registry,
                &mut seen,
                allow_viewable,
                spec_seen,
            )
        })
        || defined_value_view_facts_for_key(&subject, context, registry)
            .iter()
            .any(|fact| {
                fact_has_type_signature(
                    fact,
                    &subject,
                    signature,
                    context,
                    registry,
                    &mut seen,
                    allow_viewable,
                    spec_seen,
                )
            })
}

/// Returns the concrete type arguments through which `subject` has `signature`.
/// This follows the same requirement/extension/refinement paths used by
/// [`has_type_signature`], but retains the matching type's arguments so a
/// provided member can instantiate references to its owner's type parameters.
fn type_actuals_for_signature(
    subject: &str,
    signature: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<Vec<String>> {
    let subject = context.normalize_key(subject);
    let mut seen = HashSet::new();
    let mut spec_seen = HashSet::new();
    context
        .facts
        .iter()
        .find_map(|fact| {
            fact_type_actuals_for_signature(
                fact,
                &subject,
                signature,
                context,
                registry,
                &mut seen,
                &mut spec_seen,
            )
        })
        .or_else(|| {
            defined_output_facts_for_key(&subject, context, registry)
                .iter()
                .find_map(|fact| {
                    fact_type_actuals_for_signature(
                        fact,
                        &subject,
                        signature,
                        context,
                        registry,
                        &mut seen,
                        &mut spec_seen,
                    )
                })
        })
}

fn fact_type_actuals_for_signature(
    fact: &TypeFact,
    subject: &str,
    signature: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
    spec_seen: &mut HashSet<TypeFact>,
) -> Option<Vec<String>> {
    let fact = context.normalize_fact(fact);
    if !seen.insert(fact.clone()) {
        return None;
    }

    match &fact {
        TypeFact::Is {
            subject: fact_subject,
            ty,
            signature: fact_signature,
        } if fact_subject == subject && fact_signature == signature => {
            return actuals_for_type_key(signature, ty);
        }
        TypeFact::RefinedIs {
            subject: fact_subject,
            ty,
            signature: fact_signature,
            ..
        } if fact_subject == subject && fact_signature == signature => {
            return actuals_for_refined_type_key(signature, ty);
        }
        _ => {}
    }

    command_requirement_facts(&fact, context, registry)
        .iter()
        .find_map(|next| {
            fact_type_actuals_for_signature(
                next, subject, signature, context, registry, seen, spec_seen,
            )
        })
        .or_else(|| {
            reduce_extension_fact(&fact, context, registry)
                .iter()
                .find_map(|next| {
                    fact_type_actuals_for_signature(
                        next, subject, signature, context, registry, seen, spec_seen,
                    )
                })
        })
        .or_else(|| {
            reduce_refined_fact(&fact, context, registry)
                .iter()
                .find_map(|next| {
                    fact_type_actuals_for_signature(
                        next, subject, signature, context, registry, seen, spec_seen,
                    )
                })
        })
        .or_else(|| {
            (matches!(fact, TypeFact::Spec { .. } | TypeFact::MemberOf { .. })
                && (fact_subject(&fact) == subject
                    || key_mentions_name(fact_subject(&fact), subject)))
            .then(|| {
                reduce_spec_or_member_fact(&fact, context, registry, spec_seen)
                    .iter()
                    .find_map(|next| {
                        fact_type_actuals_for_signature(
                            next, subject, signature, context, registry, seen, spec_seen,
                        )
                    })
            })
            .flatten()
        })
}

fn fact_has_type_signature(
    fact: &TypeFact,
    subject: &str,
    signature: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
    allow_viewable: bool,
    spec_seen: &mut HashSet<TypeFact>,
) -> bool {
    let fact = context.normalize_fact(fact);
    if !seen.insert(fact.clone()) {
        return false;
    }

    if matches!(
        &fact,
        TypeFact::Is {
            subject: fact_subject,
            signature: fact_signature,
            ..
        } if fact_subject == subject && fact_signature == signature
    ) {
        return true;
    }
    if matches!(
        &fact,
        TypeFact::RefinedIs {
            subject: fact_subject,
            signature: fact_signature,
            ..
        } if fact_subject == subject && fact_signature == signature
    ) {
        return true;
    }

    // A value known to be one member of an equivalence class has the type
    // signature of every other member of the class (they are interchangeable, and
    // provide the same capabilities per the `Equivalent:` validation). This lets a
    // provided symbol or spec operator resolve through the class.
    if let TypeFact::Is {
        subject: fact_subject,
        signature: fact_signature,
        ..
    } = &fact
        && fact_subject == subject
        && signatures_are_equivalent(fact_signature, signature, registry)
    {
        return true;
    }

    command_requirement_facts(&fact, context, registry)
        .iter()
        .any(|fact| {
            fact_has_type_signature(
                fact,
                subject,
                signature,
                context,
                registry,
                seen,
                allow_viewable,
                spec_seen,
            )
        })
        || reduce_extension_fact(&fact, context, registry)
            .iter()
            .any(|fact| {
                fact_has_type_signature(
                    fact,
                    subject,
                    signature,
                    context,
                    registry,
                    seen,
                    allow_viewable,
                    spec_seen,
                )
            })
        || reduce_refined_fact(&fact, context, registry)
            .iter()
            .any(|fact| {
                fact_has_type_signature(
                    fact,
                    subject,
                    signature,
                    context,
                    registry,
                    seen,
                    allow_viewable,
                    spec_seen,
                )
            })
        || (matches!(fact, TypeFact::Spec { .. } | TypeFact::MemberOf { .. })
            && (fact_subject(&fact) == subject
                || key_mentions_name(fact_subject(&fact), subject))
            && reduce_spec_or_member_fact(&fact, context, registry, spec_seen)
                .iter()
                .any(|fact| {
                    fact_has_type_signature(
                        fact,
                        subject,
                        signature,
                        context,
                        registry,
                        seen,
                        allow_viewable,
                        spec_seen,
                    )
                }))
        || allow_viewable
            && viewable_facts_from_fact(&fact, context, registry)
                .iter()
                .any(|fact| {
                    fact_has_type_signature(
                        fact, subject, signature, context, registry, seen, true, spec_seen,
                    )
                })
}

fn command_requirement_facts(
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let Some((signature, actuals)) = command_fact_signature_and_actuals(fact) else {
        return Vec::new();
    };
    let Some(info) = registry.type_infos.get(&signature) else {
        return Vec::new();
    };

    let mut substitutions = info
        .parameters
        .iter()
        .zip(actuals)
        .map(|(name, actual)| (name.clone(), context.normalize_key(&actual)))
        .collect::<HashMap<_, _>>();
    for (index, name) in info.hidden_parameters.iter().enumerate() {
        substitutions.insert(name.clone(), "#".repeat(index + 1));
    }

    // This derived context is used only to normalize instantiated requirement
    // facts. Avoid cloning every known fact, symbol, literal, and
    // disambiguation during each recursive type lookup.
    let mut requirement_context = TypeContext {
        substitutions: context.substitutions.clone(),
        substitution_map: context.substitution_map.clone(),
        ..TypeContext::default()
    };
    for (left, right) in &info.substitutions {
        requirement_context.add_substitution(
            substitute_key(left, &substitutions),
            substitute_key(right, &substitutions),
        );
    }

    info.requirements
        .iter()
        .filter(|requirement| {
            !info
                .using_parameters
                .iter()
                .any(|name| fact_mentions_name(requirement, name))
        })
        .map(|requirement| {
            requirement_context.normalize_fact(&substitute_fact(requirement, &substitutions))
        })
        .collect()
}

fn command_fact_signature_and_actuals(fact: &TypeFact) -> Option<(String, Vec<String>)> {
    match fact {
        TypeFact::Is { ty, signature, .. } => {
            Some((signature.clone(), actuals_for_type_key(signature, ty)?))
        }
        TypeFact::RefinedIs { ty, signature, .. } => Some((
            signature.clone(),
            actuals_for_refined_type_key(signature, ty)?,
        )),
        TypeFact::InfixSpec {
            subject,
            signature,
            args,
            target,
        } => {
            let mut actuals = Vec::with_capacity(args.len() + 2);
            actuals.push(subject.clone());
            actuals.extend(args.iter().cloned());
            actuals.push(target.clone());
            Some((signature.clone(), actuals))
        }
        TypeFact::Spec { .. } | TypeFact::MemberOf { .. } | TypeFact::FunctionType { .. } => None,
    }
}

fn function_type_facts_for_subject(
    subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    let subject = context.normalize_key(subject);
    let mut seen = HashSet::new();
    let mut result = Vec::new();

    for fact in &context.facts {
        collect_function_type_facts(fact, &subject, context, registry, &mut seen, &mut result);
    }

    result
}

fn collect_function_type_facts(
    fact: &TypeFact,
    subject: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
    result: &mut Vec<TypeFact>,
) {
    let fact = context.normalize_fact(fact);
    if !seen.insert(fact.clone()) {
        return;
    }

    if matches!(
        &fact,
        TypeFact::FunctionType {
            subject: fact_subject,
            ..
        } if fact_subject == subject
    ) {
        result.push(fact.clone());
    }

    for extended in reduce_extension_fact(&fact, context, registry) {
        collect_function_type_facts(&extended, subject, context, registry, seen, result);
    }
}

fn function_type_implies_required(
    fact: &TypeFact,
    required: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
    seen: &mut HashSet<TypeFact>,
    allow_viewable: bool,
) -> bool {
    let TypeFact::FunctionType {
        subject,
        inputs,
        output,
        variadic_input,
    } = fact
    else {
        return false;
    };

    let Some((function_name, arguments)) = function_call_parts_from_fact(required) else {
        return false;
    };
    if context.normalize_key(&function_name) != context.normalize_key(subject) {
        return false;
    }

    let Some(input_checks) = function_type_input_checks(inputs, *variadic_input, &arguments) else {
        return false;
    };

    for (input, argument) in input_checks {
        let required_input = instantiate_function_type_spec(input, &argument);
        if !prove_fact_with_options(&required_input, context, registry, allow_viewable) {
            return false;
        }
    }

    let output_subject = fact_subject(required);
    let output_fact = instantiate_function_type_spec(output, output_subject);
    fact_implies_with_options(
        &output_fact,
        required,
        context,
        registry,
        seen,
        allow_viewable,
    )
}

fn function_call_parts_from_fact(fact: &TypeFact) -> Option<(String, Vec<String>)> {
    function_call_parts_from_key(fact_subject(fact))
}

fn fact_subject(fact: &TypeFact) -> &str {
    match fact {
        TypeFact::Is { subject, .. }
        | TypeFact::Spec { subject, .. }
        | TypeFact::InfixSpec { subject, .. }
        | TypeFact::RefinedIs { subject, .. }
        | TypeFact::MemberOf { subject, .. }
        | TypeFact::FunctionType { subject, .. } => subject,
    }
}

fn function_call_parts_from_key(key: &str) -> Option<(String, Vec<String>)> {
    let open_index = key.find('(')?;
    let name = key[..open_index].trim();
    if name.is_empty() {
        return None;
    }

    let rest = &key[open_index..];
    let end = find_balanced_group_end(rest, '(', ')')?;
    if end != rest.len() {
        return None;
    }

    let inside = &rest['('.len_utf8()..end - ')'.len_utf8()];
    Some((name.to_owned(), split_key_arg_list(inside)))
}

fn function_type_matches_call_arity(fact: &TypeFact, arity: usize) -> bool {
    match fact {
        TypeFact::FunctionType {
            inputs,
            variadic_input,
            ..
        } => match variadic_input {
            FunctionVariadicInput::None => inputs.len() == arity,
            FunctionVariadicInput::Tuple => arity > 0 && inputs.len() == 1,
            FunctionVariadicInput::Separate => {
                let Some(fixed_count) = inputs.len().checked_sub(1) else {
                    return false;
                };
                let min_arity = if fixed_count == 0 { 1 } else { fixed_count };
                arity >= min_arity
            }
        },
        _ => false,
    }
}

fn function_type_input_checks<'a>(
    inputs: &'a [FunctionTypeFactSpec],
    variadic_input: FunctionVariadicInput,
    arguments: &[String],
) -> Option<Vec<(&'a FunctionTypeFactSpec, String)>> {
    let has_variadic_slice = arguments
        .iter()
        .any(|argument| variadic_slice_base_name(argument).is_some());
    match variadic_input {
        FunctionVariadicInput::None => {
            if !has_variadic_slice && inputs.len() == arguments.len() {
                Some(inputs.iter().zip(arguments.iter().cloned()).collect())
            } else {
                None
            }
        }
        FunctionVariadicInput::Tuple => {
            if inputs.len() == 1 && !arguments.is_empty() {
                Some(vec![(&inputs[0], tuple_key_for_function_arguments(arguments))])
            } else {
                None
            }
        }
        FunctionVariadicInput::Separate => {
            let fixed_count = inputs.len().checked_sub(1)?;
            let min_arity = if has_variadic_slice {
                fixed_count + 1
            } else if fixed_count == 0 {
                1
            } else {
                fixed_count
            };
            if arguments.len() < min_arity {
                return None;
            }
            if has_variadic_slice
                && arguments[..fixed_count]
                    .iter()
                    .any(|argument| variadic_slice_base_name(argument).is_some())
            {
                return None;
            }
            let mut pairs = Vec::with_capacity(arguments.len());
            for (index, argument) in arguments.iter().enumerate() {
                let spec_index = index.min(fixed_count);
                pairs.push((&inputs[spec_index], argument.clone()));
            }
            Some(pairs)
        }
    }
}

fn function_type_input_checks_for_expressions<'a>(
    inputs: &'a [FunctionTypeFactSpec],
    variadic_input: FunctionVariadicInput,
    expressions: &[Expression],
    argument_keys: &[String],
) -> Option<Vec<(&'a FunctionTypeFactSpec, String)>> {
    let has_variadic_slice = expressions
        .iter()
        .any(|expression| direct_variadic_slice(expression).is_some());
    if !has_variadic_slice {
        return function_type_input_checks(inputs, variadic_input, argument_keys);
    }
    match variadic_input {
        FunctionVariadicInput::None => None,
        FunctionVariadicInput::Tuple => {
            if inputs.len() == 1 && !argument_keys.is_empty() {
                Some(vec![(
                    &inputs[0],
                    tuple_key_for_function_arguments(argument_keys),
                )])
            } else {
                None
            }
        }
        FunctionVariadicInput::Separate => {
            let fixed_count = inputs.len().checked_sub(1)?;
            if expressions.len() < fixed_count + 1 {
                return None;
            }
            if expressions[..fixed_count]
                .iter()
                .any(|expression| direct_variadic_slice(expression).is_some())
            {
                return None;
            }
            let mut pairs = Vec::with_capacity(argument_keys.len());
            for (index, argument) in argument_keys.iter().enumerate() {
                let spec_index = index.min(fixed_count);
                pairs.push((&inputs[spec_index], argument.clone()));
            }
            Some(pairs)
        }
    }
}

fn is_simple_variadic_base_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '\'' || ch == '$')
}

fn variadic_slice_base_name(key: &str) -> Option<&str> {
    if let Some((base, _)) = key.split_once("...") {
        let base = base.trim();
        if is_simple_variadic_base_name(base) {
            return Some(base);
        }
    }
    if let Some(open) = key.find('[')
        && key.ends_with(']')
    {
        let base = key[..open].trim();
        let inside = &key[open + 1..key.len() - 1];
        if is_simple_variadic_base_name(base) && inside.contains("...") {
            return Some(base);
        }
    }
    None
}

fn indexed_or_variadic_base_name(key: &str) -> Option<&str> {
    if let Some(base) = variadic_slice_base_name(key) {
        return Some(base);
    }
    if let Some(open) = key.find('[')
        && key.ends_with(']')
    {
        let base = key[..open].trim();
        if is_simple_variadic_base_name(base) {
            return Some(base);
        }
    }
    None
}

fn rebind_fact_subject_direct(fact: &TypeFact, new_subject: &str) -> TypeFact {
    let mut rebound = fact.clone();
    match &mut rebound {
        TypeFact::Is { subject, .. }
        | TypeFact::Spec { subject, .. }
        | TypeFact::InfixSpec { subject, .. }
        | TypeFact::RefinedIs { subject, .. }
        | TypeFact::MemberOf { subject, .. }
        | TypeFact::FunctionType { subject, .. } => {
            *subject = new_subject.to_owned();
        }
    }
    rebound
}

fn variadic_element_result_facts(
    base_name: &str,
    result_subject: &str,
    context: &TypeContext,
) -> Vec<TypeFact> {
    let mut result = Vec::new();
    for fact in &context.facts {
        if variadic_slice_base_name(fact_subject(fact)) == Some(base_name) {
            let rebound = rebind_fact_subject_direct(fact, result_subject);
            result.push(context.normalize_fact(&rebound));
        }
    }
    result
}

fn is_variadic_subject(subject: &IsSubject) -> bool {
    matches!(
        &subject.kind,
        IsSubjectKind::Forms(forms)
            if forms.len() == 1 && matches!(forms[0], IsSubjectForm::Variadic(_))
    )
}

fn collect_preexisting_variadic_lengths(
    subject: &IsSubject,
    context: &TypeContext,
) -> HashSet<String> {
    let mut existing = HashSet::new();
    let IsSubjectKind::Forms(forms) = &subject.kind else {
        return existing;
    };
    for form in forms {
        let IsSubjectForm::Variadic(variadic) = form else {
            continue;
        };
        for name in variadic.length.iter().chain(
            variadic
                .dimensions
                .iter()
                .flat_map(|dimensions| dimensions.row_length.iter().chain(dimensions.column_length.iter())),
        ) {
            if context.has_name(name) {
                existing.insert(name.clone());
            }
        }
    }
    existing
}

fn variadic_parameter_effective_start(variadic: &VariadicParameter) -> usize {
    variadic
        .dimensions
        .as_ref()
        .map(|dimensions| dimensions.row_start)
        .unwrap_or_else(|| {
            variadic.explicit_start.unwrap_or(if variadic.index.is_none() {
                1
            } else {
                variadic.start
            })
        })
}

fn register_variadic_declaration_index_types(
    subject: &IsSubject,
    preexisting_lengths: &HashSet<String>,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let IsSubjectKind::Forms(forms) = &subject.kind else {
        return;
    };
    for form in forms {
        let IsSubjectForm::Variadic(variadic) = form else {
            continue;
        };
        let start = variadic_parameter_effective_start(variadic);
        let specification = if start == 0 {
            registry
                .numeric_specifications
                .zero_or_positive_int
                .as_ref()
        } else {
            registry.numeric_specifications.positive_int.as_ref()
        };
        let Some(specification) = specification.cloned() else {
            continue;
        };
        context
            .variadic_index_types
            .insert(variadic.name.clone(), specification.clone());

        let mut binder_names = variadic.index.iter().cloned().collect::<Vec<_>>();
        let mut length_names = variadic.length.iter().cloned().collect::<Vec<_>>();
        if let Some(dimensions) = &variadic.dimensions {
            binder_names.push(dimensions.row_index.clone());
            binder_names.push(dimensions.column_index.clone());
            length_names.extend(dimensions.row_length.iter().cloned());
            length_names.extend(dimensions.column_length.iter().cloned());
        }
        for name in binder_names {
            context.add_fact(TypeFact::Is {
                subject: name,
                ty: specification.ty.clone(),
                signature: specification.signature.clone(),
            });
        }
        for name in length_names {
            if preexisting_lengths.contains(&name) {
                check_variadic_index_name(
                    &variadic.name,
                    &name,
                    context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
            } else {
                context.add_fact(TypeFact::Is {
                    subject: name,
                    ty: specification.ty.clone(),
                    signature: specification.signature.clone(),
                });
            }
        }
    }
}

fn tuple_key_for_function_arguments(arguments: &[String]) -> String {
    if arguments.len() == 1 {
        arguments[0].clone()
    } else {
        format!("({})", arguments.join(","))
    }
}

fn function_call_arity(expression: &Expression) -> usize {
    match &expression.kind {
        ExpressionKind::FunctionCall { arguments, .. } => arguments.len(),
        ExpressionKind::MemberCall { arguments, .. } => arguments.len(),
        ExpressionKind::MemberAccess { .. } => 0,
        _ => 0,
    }
}

fn instantiate_function_type_spec(spec: &FunctionTypeFactSpec, subject: &str) -> TypeFact {
    match spec {
        FunctionTypeFactSpec::Is { ty, signature } => TypeFact::Is {
            subject: subject.to_owned(),
            ty: ty.clone(),
            signature: signature.clone(),
        },
        FunctionTypeFactSpec::Spec { operator, target } => TypeFact::Spec {
            subject: subject.to_owned(),
            operator: operator.clone(),
            target: target.clone(),
        },
    }
}

fn check_name(
    name: &str,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    if is_literal_name(name) || context.has_name(name) {
        return;
    }

    emit_error(
        event_log,
        path,
        locator.locate_symbol(name),
        format!("Unrecognized symbol `{name}`"),
    );
}

fn is_literal_name(name: &str) -> bool {
    name.chars().all(|ch| ch.is_ascii_digit())
        || is_decimal_literal(name)
        || is_negative_integer_literal(name)
}

fn declare_header_symbols_checked(
    header: &CommandHeader,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let heading_pos = locator.locate_heading(&shape_for_header(header));
    for form in header_forms(header) {
        for symbol in form_or_declaration_target_symbols_list(form) {
            if context.has_defined_symbol(&symbol) {
                emit_error(
                    event_log,
                    path,
                    locator.locate_symbol(&symbol).or(heading_pos),
                    format!("Symbol `{symbol}` has already been defined"),
                );
            } else {
                context.declare_defined_symbol(&symbol);
            }
        }
        declare_form_or_declaration(form, context);
    }
    for variadic in header_variadic_parameters(header) {
        if context.has_defined_symbol(&variadic.name) {
            emit_error(
                event_log,
                path,
                locator.locate_symbol(&variadic.name).or(heading_pos),
                format!("Symbol `{}` has already been defined", variadic.name),
            );
        } else {
            context.declare_defined_symbol(&variadic.name);
        }
        for name in variadic_parameter_auxiliary_names(variadic) {
            context.declare_defined_symbol(&name);
        }
        let start = variadic_parameter_effective_start(variadic);
        let specification = if start == 0 {
            registry
                .numeric_specifications
                .zero_or_positive_int
                .as_ref()
        } else {
            registry.numeric_specifications.positive_int.as_ref()
        };
        let Some(specification) = specification.cloned() else {
            continue;
        };
        context
            .variadic_index_types
            .insert(variadic.name.clone(), specification.clone());

        let mut index_names = variadic
            .index
            .iter()
            .chain(variadic.length.iter())
            .cloned()
            .collect::<Vec<_>>();
        if let Some(dimensions) = &variadic.dimensions {
            index_names.push(dimensions.row_index.clone());
            index_names.push(dimensions.column_index.clone());
            index_names.extend(dimensions.row_length.iter().cloned());
            index_names.extend(dimensions.column_length.iter().cloned());
        }
        for name in index_names {
            context.add_fact(TypeFact::Is {
                subject: name,
                ty: specification.ty.clone(),
                signature: specification.signature.clone(),
            });
        }
    }
}

fn declare_header_symbols(
    header: &CommandHeader,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    for form in header_forms(header) {
        for symbol in form_or_declaration_target_symbols_list(form) {
            context.declare_defined_symbol(symbol);
        }
        declare_form_or_declaration(form, context);
    }
    for variadic in header_variadic_parameters(header) {
        context.declare_defined_symbol(variadic.name.clone());
        for name in variadic_parameter_auxiliary_names(variadic) {
            context.declare_defined_symbol(name);
        }
        let start = variadic_parameter_effective_start(variadic);
        let specification = if start == 0 {
            registry
                .numeric_specifications
                .zero_or_positive_int
                .as_ref()
        } else {
            registry.numeric_specifications.positive_int.as_ref()
        };
        let Some(specification) = specification.cloned() else {
            continue;
        };
        context
            .variadic_index_types
            .insert(variadic.name.clone(), specification.clone());

        let mut index_names = variadic
            .index
            .iter()
            .chain(variadic.length.iter())
            .cloned()
            .collect::<Vec<_>>();
        if let Some(dimensions) = &variadic.dimensions {
            index_names.push(dimensions.row_index.clone());
            index_names.push(dimensions.column_index.clone());
            index_names.extend(dimensions.row_length.iter().cloned());
            index_names.extend(dimensions.column_length.iter().cloned());
        }
        for name in index_names {
            context.add_fact(TypeFact::Is {
                subject: name,
                ty: specification.ty.clone(),
                signature: specification.signature.clone(),
            });
        }
    }
}

fn check_is_subject(
    subject: &IsSubject,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    match &subject.kind {
        IsSubjectKind::Forms(forms) => {
            for form in forms {
                match form {
                    IsSubjectForm::Form(form) => {
                        check_form_or_declaration(form, context, path, locator, event_log);
                    }
                    IsSubjectForm::PlaceholderForm(form) => {
                        check_placeholder_form(form, context, path, locator, event_log);
                    }
                    IsSubjectForm::Variadic(variadic) => {
                        check_name(&variadic.name, context, path, locator, event_log);
                        if let Some(length) = &variadic.length {
                            check_name(length, context, path, locator, event_log);
                        }
                        if let Some(dimensions) = &variadic.dimensions {
                            if let Some(length) = &dimensions.row_length {
                                check_name(length, context, path, locator, event_log);
                            }
                            if let Some(length) = &dimensions.column_length {
                                check_name(length, context, path, locator, event_log);
                            }
                        }
                    }
                }
            }
        }
        IsSubjectKind::Operator(_) => {}
    }
}

fn check_spec_subject(
    subject: &SpecSubject,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    match &subject.kind {
        SpecSubjectKind::Form(form) => {
            check_form_or_declaration(form, context, path, locator, event_log);
        }
        SpecSubjectKind::Operator(_) => {}
    }
}

fn check_form_or_declaration(
    form: &FormOrDeclaration,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    match &form.kind {
        FormOrDeclarationKind::Name(name) => {
            check_name(name, context, path, locator, event_log);
        }
        FormOrDeclarationKind::MappingParameter { owner, selector } => {
            check_name(owner, context, path, locator, event_log);
            check_name(selector.name(), context, path, locator, event_log);
        }
        FormOrDeclarationKind::FunctionDeclaration { name, form } => {
            if let Some(name) = name {
                check_name(name, context, path, locator, event_log);
            }
            check_name(&form.name, context, path, locator, event_log);
        }
        FormOrDeclarationKind::TupleDeclaration { name, form } => {
            if let Some(name) = name {
                check_name(name, context, path, locator, event_log);
            } else {
                for element in &form.elements {
                    if let TupleFormElement::Form(form) = element {
                        check_form_or_declaration(form, context, path, locator, event_log);
                    }
                }
            }
        }
        FormOrDeclarationKind::SetDeclaration { name, form } => {
            if let Some(name) = name {
                check_name(name, context, path, locator, event_log);
            } else {
                check_set_target(&form.target, context, path, locator, event_log);
            }
        }
        FormOrDeclarationKind::InfixOperator { .. }
        | FormOrDeclarationKind::PrefixOperator { .. }
        | FormOrDeclarationKind::PostfixOperator { .. } => {}
    }
}

fn check_placeholder_form(
    form: &PlaceholderForm,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    match &form.kind {
        PlaceholderFormKind::Placeholder(placeholder) => {
            check_name(&placeholder.name, context, path, locator, event_log);
        }
        PlaceholderFormKind::Variadic(parameter) => {
            check_name(&parameter.name, context, path, locator, event_log);
        }
        PlaceholderFormKind::Function {
            placeholder,
            arguments,
        } => {
            check_name(&placeholder.name, context, path, locator, event_log);
            for argument in arguments {
                check_name(&argument.name, context, path, locator, event_log);
            }
        }
    }
}

fn check_set_target(
    target: &SetTarget,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    event_log: &mut EventLog,
) {
    match &target.kind {
        SetTargetKind::Name(name) => check_name(name, context, path, locator, event_log),
        SetTargetKind::PlaceholderForm(form) => {
            check_placeholder_form(form, context, path, locator, event_log)
        }
        // Expression targets are checked after their collection specifications
        // have introduced the local placeholders and their assumptions.
        SetTargetKind::Expression { .. } => {}
        SetTargetKind::Alias { name, target } | SetTargetKind::Introduction { name, target } => {
            check_name(name, context, path, locator, event_log);
            check_set_target(target, context, path, locator, event_log);
        }
        SetTargetKind::Function { name, arguments } => {
            check_name(name, context, path, locator, event_log);
            for argument in arguments {
                check_set_target(argument, context, path, locator, event_log);
            }
        }
        SetTargetKind::Tuple(elements) => {
            for element in elements {
                if let SetTargetElement::Target(target) = element {
                    check_set_target(target, context, path, locator, event_log);
                }
            }
        }
    }
}

fn check_subset_call(
    subset: &SubsetCall,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match subset {
        SubsetCall::One { target, first, .. } => {
            check_name(target, context, path, locator, event_log);
            check_name(first, context, path, locator, event_log);
            check_variadic_index_name(target, first, context, path, locator, registry, event_log);
        }
        SubsetCall::Two {
            target,
            first,
            second,
            ..
        } => {
            check_name(target, context, path, locator, event_log);
            check_name(first, context, path, locator, event_log);
            check_name(second, context, path, locator, event_log);
            check_variadic_index_name(target, first, context, path, locator, registry, event_log);
            check_variadic_index_name(target, second, context, path, locator, registry, event_log);
        }
        SubsetCall::Nested {
            target,
            outer,
            inner_target,
            ..
        } => {
            check_name(target, context, path, locator, event_log);
            check_name(outer, context, path, locator, event_log);
            check_name(inner_target, context, path, locator, event_log);
        }
    }
}

fn check_variadic_index_name(
    target: &str,
    index: &str,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let expression = Expression::new(Span::default(), ExpressionKind::Name(index.to_owned()));
    check_variadic_index_expression(
        target,
        &expression,
        context,
        path,
        locator,
        registry,
        event_log,
    );
}

fn check_variadic_index_expression(
    target: &str,
    index: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let Some(specification) = context.variadic_index_types.get(target) else {
        return;
    };
    let child = context_with_expression_result_facts(index, context, registry);
    let subject = effective_key_for_expression(index, &child, registry);
    let required = TypeFact::Is {
        subject: subject.clone(),
        ty: specification.ty.clone(),
        signature: specification.signature.clone(),
    };
    if prove_fact(&required, &child, registry) {
        return;
    }
    emit_error(
        event_log,
        path,
        locator.locate_symbol(target),
        format!(
            "Could not establish index requirement `{subject} is {}` for variadic parameter `{target}`",
            specification.ty
        ),
    );
}

fn assume_fact_expression(
    expression: &Expression,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    // An assumed clause — a `when:` or `given:` line — is never checked as an
    // expression, so it needs its own hook to reach a type-info pass.
    record_line_types(expression, context, registry);
    match &expression.kind {
        ExpressionKind::IsType { subject, ty } => {
            check_type_expression(ty, context, path, locator, registry, event_log);
            let preexisting_end = direct_variadic_slice(subject)
                .and_then(|slice| slice.end.as_ref())
                .filter(|end| context.has_name(end))
                .cloned();
            declare_names_from_expression(subject, context);
            if let Some(slice) = direct_variadic_slice(subject) {
                register_variadic_slice_index_types(
                    slice,
                    preexisting_end.as_deref(),
                    context,
                    path,
                    locator,
                    registry,
                    event_log,
                );
            }
        }
        ExpressionKind::Coercion { value, ty } => {
            check_type_expression(ty, context, path, locator, registry, event_log);
            declare_names_from_expression(value, context);
            register_expression_collection_literal(value, context);
            check_coercion_expression(value, ty, context, path, locator, registry, event_log);
        }
        ExpressionKind::SpecStatement(statement) => {
            check_name(&statement.name, context, path, locator, event_log);
            declare_names_from_expression(&statement.subject, context);
            if let Some(fact) = fact_from_expression_in_context(expression, context) {
                check_spec_fact_supported(
                    &fact,
                    context,
                    path,
                    locator.locate_symbol(&statement.name),
                    registry,
                    event_log,
                );
            }
        }
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => {
            declare_names_from_expression(subject, context);
            check_expression(collection, context, path, locator, registry, event_log);
            register_expression_collection_literal(collection, context);
        }
        ExpressionKind::InfixSpecStatement { left, spec, right } if !spec.predicate => {
            check_inactive_expression_tail(&spec.tail, context, path, locator, registry, event_log);
            let active_spec = active_infix_spec(spec, context);
            for expression in infix_spec_arguments(&active_spec) {
                check_expression(expression, context, path, locator, registry, event_log);
            }
            check_expression(right, context, path, locator, registry, event_log);
            declare_names_from_expression(left, context);
            if let Some(fact) =
                fact_from_infix_spec_statement_in_context(left, spec, right, context)
            {
                check_spec_fact_supported(
                    &fact,
                    context,
                    path,
                    locator.locate_reference(&shape_for_infix_spec(&active_spec)),
                    registry,
                    event_log,
                );
            }
        }
        _ => check_expression(expression, context, path, locator, registry, event_log),
    }
}

fn register_variadic_slice_index_types(
    slice: &VariadicSlice,
    preexisting_end: Option<&str>,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let start = slice.start.as_deref().unwrap_or("1");
    let specification = if start == "0" {
        registry
            .numeric_specifications
            .zero_or_positive_int
            .as_ref()
    } else {
        registry.numeric_specifications.positive_int.as_ref()
    };
    let Some(specification) = specification.cloned() else {
        return;
    };
    context
        .variadic_index_types
        .insert(slice.name.clone(), specification.clone());
    if let Some(index) = &slice.index {
        context.add_fact(TypeFact::Is {
            subject: index.clone(),
            ty: specification.ty.clone(),
            signature: specification.signature.clone(),
        });
    }
    if let Some(end) = &slice.end {
        if preexisting_end == Some(end.as_str()) {
            check_variadic_index_name(&slice.name, end, context, path, locator, registry, event_log);
        } else {
            context.add_fact(TypeFact::Is {
                subject: end.clone(),
                ty: specification.ty.clone(),
                signature: specification.signature.clone(),
            });
        }
    }
}

fn declare_is_subject(subject: &IsSubject, context: &mut TypeContext) {
    match &subject.kind {
        IsSubjectKind::Forms(forms) => {
            for form in forms {
                match form {
                    IsSubjectForm::Form(form) => declare_form_or_declaration(form, context),
                    IsSubjectForm::PlaceholderForm(form) => declare_placeholder_form(form, context),
                    IsSubjectForm::Variadic(variadic) => {
                        context.declare_name(variadic.name.clone());
                        for name in variadic_parameter_auxiliary_names(variadic) {
                            context.declare_name(name);
                        }
                    }
                }
            }
        }
        // An operator subject (`x_ * y_`) introduces the operator symbol (`*`) as
        // a named value, so that a use like `a * b` resolves as the application
        // `*(a, b)` rather than an unresolved built-in operator.
        IsSubjectKind::Operator(operator) => context.declare_name(operator.text.clone()),
    }
}

fn declare_form_or_declaration(form: &FormOrDeclaration, context: &mut TypeContext) {
    match &form.kind {
        FormOrDeclarationKind::Name(name) => context.declare_name(name.clone()),
        FormOrDeclarationKind::MappingParameter { selector, .. } => {
            context.declare_name(selector.name().to_owned());
        }
        FormOrDeclarationKind::FunctionDeclaration { name, form } => {
            if let Some(name) = name {
                context.declare_name(name.clone());
                context.add_substitution(name.clone(), form.name.clone());
            }
            context.declare_name(form.name.clone());
            if let Some(placeholder) = &form.magnetic_placeholder {
                context.declare_name(placeholder.name.clone());
            }
            for placeholder in &form.placeholders {
                context.declare_name(placeholder.name.clone());
            }
            if let Some(parameter) = &form.variadic_parameter {
                context.declare_name(parameter.name.clone());
                if let Some(range) = &parameter.range {
                    context.declare_name(range.index.clone());
                    context.declare_name(range.length.clone());
                }
            }
        }
        FormOrDeclarationKind::TupleDeclaration { name, form } => {
            if let Some(name) = name {
                context.declare_name(name.clone());
            }
            for element in &form.elements {
                match element {
                    TupleFormElement::Form(form) => declare_form_or_declaration(form, context),
                    // An operator component (e.g. the `*` in `M ::= (X, *)`) is a
                    // named symbol too, so that `x * y` can resolve as `*(x, y)`.
                    TupleFormElement::Operator(operator) => {
                        context.declare_name(operator.text.clone());
                    }
                }
            }
        }
        FormOrDeclarationKind::SetDeclaration { name, form } => {
            if let Some(name) = name {
                context.declare_name(name.clone());
            }
            declare_set_target(&form.target, context);
        }
        // An operator form (`x_ * y_`, `neg| x_`, `x_ !`) introduces both its
        // placeholders and the operator symbol itself as named values, so a use
        // like `a * b` resolves as the application `*(a, b)`.
        FormOrDeclarationKind::InfixOperator {
            left,
            operator,
            right,
        } => {
            context.declare_name(left.name.clone());
            context.declare_name(operator.text.clone());
            context.declare_name(right.name.clone());
        }
        FormOrDeclarationKind::PrefixOperator {
            operator,
            placeholder,
        }
        | FormOrDeclarationKind::PostfixOperator {
            placeholder,
            operator,
        } => {
            context.declare_name(operator.text.clone());
            context.declare_name(placeholder.name.clone());
        }
    }
}

fn declare_placeholder_form(form: &PlaceholderForm, context: &mut TypeContext) {
    match &form.kind {
        PlaceholderFormKind::Placeholder(placeholder) => {
            context.declare_name(placeholder.name.clone());
        }
        PlaceholderFormKind::Variadic(parameter) => {
            context.declare_name(parameter.name.clone());
            if let Some(range) = &parameter.range {
                context.declare_name(range.index.clone());
                context.declare_name(range.length.clone());
            }
        }
        PlaceholderFormKind::Function {
            placeholder,
            arguments,
        } => {
            context.declare_name(placeholder.name.clone());
            for argument in arguments {
                context.declare_name(argument.name.clone());
            }
        }
    }
}

fn declare_set_target(target: &SetTarget, context: &mut TypeContext) {
    match &target.kind {
        SetTargetKind::Name(name) => context.declare_name(name.clone()),
        SetTargetKind::PlaceholderForm(form) => declare_placeholder_form(form, context),
        SetTargetKind::Expression { placeholders, .. } => {
            for name in placeholders {
                context.declare_name(name.clone());
            }
        }
        SetTargetKind::Alias { name, target } | SetTargetKind::Introduction { name, target } => {
            context.declare_name(name.clone());
            declare_set_target(target, context);
        }
        SetTargetKind::Function { name, arguments } => {
            context.declare_name(name.clone());
            for argument in arguments {
                declare_set_target(argument, context);
            }
        }
        SetTargetKind::Tuple(elements) => {
            for element in elements {
                if let SetTargetElement::Target(target) = element {
                    declare_set_target(target, context);
                }
            }
        }
    }
}

fn declare_names_from_expression(expression: &Expression, context: &mut TypeContext) {
    match &expression.kind {
        ExpressionKind::Name(name) | ExpressionKind::InferredName(name) => {
            context.declare_name(name.clone())
        }
        ExpressionKind::VariadicSlice(slice) => {
            context.declare_name(slice.name.clone());
            for name in variadic_slice_referenced_names(slice) {
                context.declare_name(name);
            }
        }
        ExpressionKind::VariadicAssignment { target, value } => {
            context.declare_name(target.name.clone());
            for name in variadic_slice_referenced_names(target) {
                context.declare_name(name);
            }
            declare_names_from_expression(value, context);
        }
        ExpressionKind::FunctionCall { name, arguments } => {
            context.declare_name(name.clone());
            for argument in arguments {
                declare_names_from_expression(argument, context);
            }
        }
        ExpressionKind::FunctionNamedCall { name, elements } => {
            context.declare_name(name.clone());
            for element in elements {
                match &element.lhs {
                    FunctionNamedExpressionElementLhs::Name(name) => {
                        context.declare_name(name.clone());
                    }
                    FunctionNamedExpressionElementLhs::SubsetCall(subset) => {
                        declare_subset_call_names(subset, context);
                    }
                }
                declare_names_from_expression(&element.expression, context);
            }
        }
        ExpressionKind::MemberCall {
            owner, arguments, ..
        } => {
            declare_names_from_expression(owner, context);
            for argument in arguments {
                declare_names_from_expression(argument, context);
            }
        }
        ExpressionKind::MemberAccess { owner, .. } => {
            declare_names_from_expression(owner, context);
        }
        ExpressionKind::Tuple(elements) => {
            for element in elements {
                if let TupleExpressionElement::Expression(expression) = element {
                    declare_names_from_expression(expression, context);
                }
            }
        }
        ExpressionKind::Set(set) => {
            declare_set_target(&set.target, context);
            for spec in &set.specs {
                declare_names_from_expression(spec, context);
            }
            if let Some(predicate) = &set.predicate {
                declare_names_from_set_predicate(predicate, context);
            }
        }
        ExpressionKind::Grouped { expression, .. }
        | ExpressionKind::Labeled { expression, .. }
        | ExpressionKind::Prefix { expression, .. }
        | ExpressionKind::Postfix { expression, .. } => {
            declare_names_from_expression(expression, context);
        }
        ExpressionKind::SubsetCall(subset) => declare_subset_call_names(subset, context),
        ExpressionKind::IndexedCall(call) => {
            context.declare_name(call.target.clone());
            for index in &call.indices {
                declare_names_from_expression(index, context);
            }
        }
        ExpressionKind::Command(command) => {
            let active_command = active_command_expression(command, context);
            for expression in command_expression_arguments(&active_command) {
                declare_names_from_expression(expression, context);
            }
        }
        ExpressionKind::BuiltinCommand(_) => {}
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            declare_names_from_expression(left, context);
            let active_command = active_infix_command(command, context);
            for expression in infix_command_arguments(&active_command) {
                declare_names_from_expression(expression, context);
            }
            declare_names_from_expression(right, context);
        }
        ExpressionKind::InfixSpecStatement { left, spec, right } => {
            declare_names_from_expression(left, context);
            let active_spec = active_infix_spec(spec, context);
            for expression in infix_spec_arguments(&active_spec) {
                declare_names_from_expression(expression, context);
            }
            declare_names_from_expression(right, context);
        }
        ExpressionKind::Binary { left, right, .. } => {
            declare_names_from_expression(left, context);
            declare_names_from_expression(right, context);
        }
        ExpressionKind::SpecStatement(statement) => {
            declare_names_from_expression(&statement.subject, context);
            context.declare_name(statement.name.clone());
        }
        ExpressionKind::SpecPredicate(statement) => {
            declare_names_from_expression(&statement.subject, context);
            context.declare_name(statement.name.clone());
        }
        ExpressionKind::SpecStatementExpr {
            subject, target, ..
        } => {
            declare_names_from_expression(subject, context);
            declare_names_from_expression(target, context);
        }
        ExpressionKind::SpecLiteral(literal) => match &literal.form {
            SpecLiteralForm::Is(ty) => declare_names_from_type_expression(ty, context),
            SpecLiteralForm::Spec { target, .. } => declare_names_from_expression(target, context),
        },
        ExpressionKind::Satisfies { subject, spec } => {
            declare_names_from_expression(subject, context);
            declare_names_from_expression(spec, context);
        }
        ExpressionKind::Mapping { lhs, rhs } => {
            declare_names_from_expression(lhs, context);
            declare_names_from_expression(rhs, context);
        }
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => {
            declare_names_from_expression(subject, context);
            declare_names_from_expression(collection, context);
        }
        ExpressionKind::FreshFor { symbol, target } => {
            declare_names_from_expression(symbol, context);
            declare_names_from_expression(target, context);
        }
        ExpressionKind::IsPredicate { subject, command }
        | ExpressionKind::IsNotPredicate { subject, command } => {
            declare_names_from_expression(subject, context);
            let active_command = active_command_expression(command, context);
            for expression in command_expression_arguments(&active_command) {
                declare_names_from_expression(expression, context);
            }
        }
        ExpressionKind::IsBuiltinPredicate { subject, ty }
        | ExpressionKind::IsNotBuiltinPredicate { subject, ty } => {
            declare_names_from_expression(subject, context);
            declare_names_from_type_expression(ty, context);
        }
        ExpressionKind::IsRefinedPredicate { subject, command }
        | ExpressionKind::IsNotRefinedPredicate { subject, command } => {
            declare_names_from_expression(subject, context);
            let active_command = active_refined_command_expression(command, context);
            for expression in refined_command_expression_arguments(&active_command) {
                declare_names_from_expression(expression, context);
            }
        }
        ExpressionKind::IsType { subject, ty } => {
            declare_names_from_expression(subject, context);
            declare_names_from_type_expression(ty, context);
        }
        ExpressionKind::Coercion { ty, value, .. } => {
            declare_names_from_type_expression(ty, context);
            declare_names_from_expression(value, context);
        }
    }
}

fn declare_names_from_type_expression(ty: &TypeExpression, context: &mut TypeContext) {
    match ty {
        TypeExpression::Builtin { .. } | TypeExpression::Parameter { .. } => {}
        TypeExpression::Command(command) => {
            let active_command = active_command_expression(command, context);
            for expression in command_expression_arguments(&active_command) {
                declare_names_from_expression(expression, context);
            }
        }
        TypeExpression::RefinedCommand(command) => {
            let active_command = active_refined_command_expression(command, context);
            for expression in refined_command_expression_arguments(&active_command) {
                declare_names_from_expression(expression, context);
            }
        }
        TypeExpression::Tuple(tuple) => {
            for spec in &tuple.elements {
                declare_names_from_function_type_spec(spec, context);
            }
        }
        TypeExpression::Set(set) => match &set.element {
            SetTypeElement::Spec(spec) => declare_names_from_function_type_spec(spec, context),
            SetTypeElement::Tuple(tuple) => {
                for spec in &tuple.elements {
                    declare_names_from_function_type_spec(spec, context);
                }
            }
        },
        TypeExpression::Function(function_type) => {
            for spec in function_type
                .inputs
                .iter()
                .chain(std::iter::once(&function_type.output))
            {
                declare_names_from_function_type_spec(spec, context);
            }
        }
    }
}

fn declare_names_from_set_predicate(predicate: &SetPredicate, context: &mut TypeContext) {
    match predicate {
        SetPredicate::Expression(expression) => declare_names_from_expression(expression, context),
        SetPredicate::Definition { target, value, .. } => {
            declare_set_target(target, context);
            declare_names_from_expression(value, context);
        }
    }
}

fn declare_names_from_function_type_spec(spec: &FunctionTypeSpec, context: &mut TypeContext) {
    match &spec.kind {
        FunctionTypeSpecKind::Is(ty) => declare_names_from_type_expression(ty, context),
        FunctionTypeSpecKind::Spec { target, .. } => declare_names_from_expression(target, context),
    }
}

fn declare_subset_call_names(subset: &SubsetCall, context: &mut TypeContext) {
    match subset {
        SubsetCall::One { target, first, .. } => {
            context.declare_name(target.clone());
            context.declare_name(first.clone());
        }
        SubsetCall::Two {
            target,
            first,
            second,
            ..
        } => {
            context.declare_name(target.clone());
            context.declare_name(first.clone());
            context.declare_name(second.clone());
        }
        SubsetCall::Nested {
            target,
            outer,
            inner_target,
            ..
        } => {
            context.declare_name(target.clone());
            context.declare_name(outer.clone());
            context.declare_name(inner_target.clone());
        }
    }
}

/// Rewrites an expression, replacing each `Name`/`InferredName` leaf (and each
/// bare-name type `TypeExpression::Parameter`) whose name is a key of
/// `substitutions` with the mapped expression. Used to instantiate a command's
/// set-definition body with its actual arguments at a membership use site.
fn substitute_expression(
    expression: &Expression,
    substitutions: &HashMap<String, Expression>,
) -> Expression {
    let sub = |expr: &Expression| substitute_expression(expr, substitutions);
    let boxed = |expr: &Expression| Box::new(substitute_expression(expr, substitutions));
    let kind = match &expression.kind {
        ExpressionKind::Name(name) | ExpressionKind::InferredName(name) => {
            if let Some(replacement) = substitutions.get(name) {
                return replacement.clone();
            }
            expression.kind.clone()
        }
        ExpressionKind::FunctionCall { name, arguments } => match substitutions.get(name) {
            // A replaced callee only makes sense if it is itself a name.
            Some(Expression {
                kind: ExpressionKind::Name(new_name),
                ..
            }) => ExpressionKind::FunctionCall {
                name: new_name.clone(),
                arguments: arguments.iter().map(sub).collect(),
            },
            _ => ExpressionKind::FunctionCall {
                name: name.clone(),
                arguments: arguments.iter().map(sub).collect(),
            },
        },
        ExpressionKind::MemberCall {
            owner,
            name,
            arguments,
        } => ExpressionKind::MemberCall {
            owner: boxed(owner),
            name: name.clone(),
            arguments: arguments.iter().map(sub).collect(),
        },
        ExpressionKind::MemberAccess { owner, name } => ExpressionKind::MemberAccess {
            owner: boxed(owner),
            name: name.clone(),
        },
        ExpressionKind::Tuple(elements) => ExpressionKind::Tuple(
            elements
                .iter()
                .map(|element| match element {
                    TupleExpressionElement::Expression(expr) => {
                        TupleExpressionElement::Expression(sub(expr))
                    }
                    other => other.clone(),
                })
                .collect(),
        ),
        ExpressionKind::Set(set) => {
            ExpressionKind::Set(substitute_set_expression(set, substitutions))
        }
        ExpressionKind::Grouped {
            expression,
            dot_delimited,
        } => ExpressionKind::Grouped {
            expression: boxed(expression),
            dot_delimited: *dot_delimited,
        },
        ExpressionKind::Labeled { expression, label } => ExpressionKind::Labeled {
            expression: boxed(expression),
            label: label.clone(),
        },
        ExpressionKind::Command(command) => {
            ExpressionKind::Command(substitute_command_expression(command, substitutions))
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => ExpressionKind::InfixCommand {
            left: boxed(left),
            command: command.clone(),
            right: boxed(right),
        },
        ExpressionKind::Prefix {
            operator,
            expression,
        } => ExpressionKind::Prefix {
            operator: operator.clone(),
            expression: boxed(expression),
        },
        ExpressionKind::Postfix {
            expression,
            operator,
        } => ExpressionKind::Postfix {
            expression: boxed(expression),
            operator: operator.clone(),
        },
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => ExpressionKind::Binary {
            left: boxed(left),
            operator: operator.clone(),
            right: boxed(right),
        },
        ExpressionKind::SpecStatement(statement) => {
            // A collection-body parameter can be instantiated by a compound
            // collection expression, which requires the expression-target form.
            if let Some(target) = substitutions.get(&statement.name) {
                ExpressionKind::SpecStatementExpr {
                    subject: boxed(&statement.subject),
                    operator: statement.operator.clone(),
                    target: Box::new(target.clone()),
                }
            } else {
                ExpressionKind::SpecStatement(SpecStatement {
                    span: statement.span,
                    subject: boxed(&statement.subject),
                    operator: statement.operator.clone(),
                    name: statement.name.clone(),
                })
            }
        }
        ExpressionKind::SpecStatementExpr {
            subject,
            operator,
            target,
        } => ExpressionKind::SpecStatementExpr {
            subject: boxed(subject),
            operator: operator.clone(),
            target: boxed(target),
        },
        ExpressionKind::SpecLiteral(literal) => ExpressionKind::SpecLiteral(SpecLiteral {
            span: literal.span,
            form: match &literal.form {
                SpecLiteralForm::Is(ty) => {
                    SpecLiteralForm::Is(substitute_type_expression(ty, substitutions))
                }
                SpecLiteralForm::Spec { operator, target } => SpecLiteralForm::Spec {
                    operator: operator.clone(),
                    target: boxed(target),
                },
            },
        }),
        ExpressionKind::Satisfies { subject, spec } => ExpressionKind::Satisfies {
            subject: boxed(subject),
            spec: boxed(spec),
        },
        ExpressionKind::Mapping { lhs, rhs } => ExpressionKind::Mapping {
            lhs: boxed(lhs),
            rhs: boxed(rhs),
        },
        ExpressionKind::IsType { subject, ty } => ExpressionKind::IsType {
            subject: boxed(subject),
            ty: substitute_type_expression(ty, substitutions),
        },
        ExpressionKind::IsBuiltinPredicate { subject, ty } => ExpressionKind::IsBuiltinPredicate {
            subject: boxed(subject),
            ty: substitute_type_expression(ty, substitutions),
        },
        ExpressionKind::IsNotBuiltinPredicate { subject, ty } => {
            ExpressionKind::IsNotBuiltinPredicate {
                subject: boxed(subject),
                ty: substitute_type_expression(ty, substitutions),
            }
        }
        ExpressionKind::Coercion { value, ty } => ExpressionKind::Coercion {
            value: boxed(value),
            ty: substitute_type_expression(ty, substitutions),
        },
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => ExpressionKind::MemberOf {
            subject: boxed(subject),
            collection: boxed(collection),
        },
        ExpressionKind::FreshFor { symbol, target } => ExpressionKind::FreshFor {
            symbol: boxed(symbol),
            target: boxed(target),
        },
        // Predicate/command-heavy and leaf nodes not expected to carry substitutable
        // parameters inside a set-definition body are left unchanged.
        other => other.clone(),
    };
    Expression::new(expression.span, kind)
}

fn substitute_set_expression(
    set: &SetExpression,
    substitutions: &HashMap<String, Expression>,
) -> SetExpression {
    let target = match &set.target.kind {
        SetTargetKind::Expression {
            expression,
            placeholders,
        } => {
            let mut target_substitutions = substitutions.clone();
            for placeholder in placeholders {
                target_substitutions.remove(placeholder);
            }
            SetTarget::new(
                set.target.span,
                SetTargetKind::Expression {
                    expression: Box::new(substitute_expression(expression, &target_substitutions)),
                    placeholders: placeholders.clone(),
                },
            )
        }
        _ => set.target.clone(),
    };
    SetExpression {
        span: set.span,
        target,
        specs: set
            .specs
            .iter()
            .map(|spec| substitute_expression(spec, substitutions))
            .collect(),
        predicate: set.predicate.as_ref().map(|predicate| match predicate {
            SetPredicate::Expression(expr) => {
                SetPredicate::Expression(Box::new(substitute_expression(expr, substitutions)))
            }
            other => other.clone(),
        }),
    }
}

fn substitute_command_expression(
    command: &CommandExpression,
    substitutions: &HashMap<String, Expression>,
) -> CommandExpression {
    let mut result = command.clone();
    for group in &mut result.head_args {
        for expr in &mut group.expressions {
            *expr = substitute_expression(expr, substitutions);
        }
    }
    for part in &mut result.tail {
        for group in &mut part.args {
            for expr in &mut group.expressions {
                *expr = substitute_expression(expr, substitutions);
            }
        }
    }
    for group in &mut result.paren_args {
        for expr in &mut group.expressions {
            *expr = substitute_expression(expr, substitutions);
        }
    }
    result
}

/// Substitutes into a type position. A bare-name type `Parameter(T)` whose name is
/// mapped is replaced by the actual argument reinterpreted as a type (a command
/// like `\real` becomes `TypeExpression::Command`).
fn substitute_type_expression(
    ty: &TypeExpression,
    substitutions: &HashMap<String, Expression>,
) -> TypeExpression {
    match ty {
        TypeExpression::Parameter { span, name } => match substitutions.get(name) {
            Some(replacement) => expression_as_type_expression(replacement).unwrap_or_else(|| {
                TypeExpression::Parameter {
                    span: *span,
                    name: name.clone(),
                }
            }),
            None => ty.clone(),
        },
        TypeExpression::Command(command) => {
            TypeExpression::Command(substitute_command_expression(command, substitutions))
        }
        TypeExpression::Tuple(tuple) => TypeExpression::Tuple(TupleType {
            span: tuple.span,
            elements: tuple
                .elements
                .iter()
                .map(|spec| substitute_function_type_spec_expression(spec, substitutions))
                .collect(),
        }),
        TypeExpression::Set(set) => TypeExpression::Set(SetType {
            span: set.span,
            element: match &set.element {
                SetTypeElement::Spec(spec) => SetTypeElement::Spec(
                    substitute_function_type_spec_expression(spec, substitutions),
                ),
                SetTypeElement::Tuple(tuple) => SetTypeElement::Tuple(TupleType {
                    span: tuple.span,
                    elements: tuple
                        .elements
                        .iter()
                        .map(|spec| substitute_function_type_spec_expression(spec, substitutions))
                        .collect(),
                }),
            },
        }),
        TypeExpression::Function(function) => TypeExpression::Function(FunctionType {
            span: function.span,
            inputs: function
                .inputs
                .iter()
                .map(|spec| substitute_function_type_spec_expression(spec, substitutions))
                .collect(),
            output: substitute_function_type_spec_expression(&function.output, substitutions),
        }),
        other => other.clone(),
    }
}

fn substitute_function_type_spec_expression(
    spec: &FunctionTypeSpec,
    substitutions: &HashMap<String, Expression>,
) -> FunctionTypeSpec {
    let mut result = spec.clone();
    result.kind = match &spec.kind {
        FunctionTypeSpecKind::Is(ty) => {
            FunctionTypeSpecKind::Is(Box::new(substitute_type_expression(ty, substitutions)))
        }
        FunctionTypeSpecKind::Spec { operator, target } => FunctionTypeSpecKind::Spec {
            operator: operator.clone(),
            target: Box::new(substitute_expression(target, substitutions)),
        },
    };
    result
}

/// Reinterprets an expression used as a type (e.g. the `\real` argument bound to a
/// `\\type` parameter) as a `TypeExpression`.
fn expression_as_type_expression(expression: &Expression) -> Option<TypeExpression> {
    match &expression.kind {
        ExpressionKind::Command(command) => Some(TypeExpression::Command(command.clone())),
        ExpressionKind::Name(name) | ExpressionKind::InferredName(name) => {
            Some(TypeExpression::Parameter {
                span: expression.span,
                name: name.clone(),
            })
        }
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            expression_as_type_expression(expression)
        }
        _ => None,
    }
}

fn substitute_fact(fact: &TypeFact, substitutions: &HashMap<String, String>) -> TypeFact {
    match fact {
        TypeFact::Is {
            subject,
            ty,
            signature,
        } => TypeFact::Is {
            subject: substitute_key(subject, substitutions),
            ty: substitute_key(ty, substitutions),
            signature: signature.clone(),
        },
        TypeFact::Spec {
            subject,
            operator,
            target,
        } => TypeFact::Spec {
            subject: substitute_key(subject, substitutions),
            operator: operator.clone(),
            target: substitute_key(target, substitutions),
        },
        TypeFact::InfixSpec {
            subject,
            signature,
            args,
            target,
        } => TypeFact::InfixSpec {
            subject: substitute_key(subject, substitutions),
            signature: signature.clone(),
            args: args
                .iter()
                .map(|arg| substitute_key(arg, substitutions))
                .collect(),
            target: substitute_key(target, substitutions),
        },
        TypeFact::RefinedIs {
            subject,
            ty,
            signature,
            base_ty,
            base_signature,
        } => TypeFact::RefinedIs {
            subject: substitute_key(subject, substitutions),
            ty: substitute_key(ty, substitutions),
            signature: signature.clone(),
            base_ty: substitute_key(base_ty, substitutions),
            base_signature: base_signature.clone(),
        },
        TypeFact::MemberOf {
            subject,
            collection,
        } => TypeFact::MemberOf {
            subject: substitute_key(subject, substitutions),
            collection: substitute_key(collection, substitutions),
        },
        TypeFact::FunctionType {
            subject,
            inputs,
            output,
            variadic_input,
        } => TypeFact::FunctionType {
            subject: substitute_key(subject, substitutions),
            inputs: inputs
                .iter()
                .map(|spec| substitute_function_type_spec(spec, substitutions))
                .collect(),
            output: substitute_function_type_spec(output, substitutions),
            variadic_input: *variadic_input,
        },
    }
}

fn substitute_function_type_spec(
    spec: &FunctionTypeFactSpec,
    substitutions: &HashMap<String, String>,
) -> FunctionTypeFactSpec {
    match spec {
        FunctionTypeFactSpec::Is { ty, signature } => FunctionTypeFactSpec::Is {
            ty: substitute_key(ty, substitutions),
            signature: signature.clone(),
        },
        FunctionTypeFactSpec::Spec { operator, target } => FunctionTypeFactSpec::Spec {
            operator: operator.clone(),
            target: substitute_key(target, substitutions),
        },
    }
}

fn substitute_key(key: &str, substitutions: &HashMap<String, String>) -> String {
    if substitutions.is_empty() {
        return key.to_owned();
    }

    // Find token-aligned occurrences with the standard library's optimized
    // substring search. The former character-by-character loop tested every
    // substitution at every byte position, making normalization quadratic in
    // `key length × substitution count` on large typing contexts.
    let mut replacements: Vec<Option<(usize, &str)>> = vec![None; key.len()];
    for (name, value) in substitutions {
        if name.is_empty() {
            continue;
        }
        for (index, _) in key.match_indices(name) {
            if is_name_boundary(key, index, false)
                && is_name_boundary(key, index + name.len(), true)
                && replacements[index].is_none_or(|(length, _)| name.len() > length)
            {
                replacements[index] = Some((name.len(), value));
            }
        }
    }

    let mut result = String::with_capacity(key.len());
    let mut index = 0;
    while index < key.len() {
        if let Some((len, value)) = replacements[index] {
            result.push_str(value);
            index += len;
            continue;
        }

        let rest = &key[index..];
        let ch = rest.chars().next().expect("non-empty rest");
        result.push(ch);
        index += ch.len_utf8();
    }
    result
}

fn key_mentions_name(key: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }

    key.match_indices(name).any(|(index, _)| {
        is_name_boundary(key, index, false) && is_name_boundary(key, index + name.len(), true)
    })
}

fn is_name_boundary(text: &str, index: usize, after: bool) -> bool {
    if index == 0 || index == text.len() {
        return true;
    }
    let ch = if after {
        text[index..].chars().next()
    } else {
        text[..index].chars().next_back()
    };
    match ch {
        Some('\\') if !after => false,
        Some(ch) => !ch.is_ascii_alphanumeric() && ch != '_',
        None => true,
    }
}

fn facts_from_is_or_via_item_in_context(
    item: &IsOrViaItem,
    context: &TypeContext,
) -> Vec<TypeFact> {
    match item {
        IsOrViaItem::IsVia(statement) => facts_from_is_statement(&statement.is_statement),
        IsOrViaItem::Declaration(statement) => {
            facts_from_declaration_statement_in_context(statement, context)
        }
        IsOrViaItem::Have(group) => have_group_declarations(group)
            .flat_map(|statement| facts_from_declaration_statement_in_context(statement, context))
            .collect(),
        IsOrViaItem::Labeled { item, .. } => facts_from_is_or_via_item_in_context(item, context),
    }
}

/// The declaration statements a `have:` group's `have:` clauses stand for — the
/// specification the group provides. Non-declaration `have:` clauses (bare
/// statements or expressions) contribute no typing facts.
fn have_group_declarations(group: &HaveGroup) -> impl Iterator<Item = &DeclarationStatement> {
    group
        .have
        .arguments
        .iter()
        .filter_map(|clause| match clause {
            Clause::Declaration(statement) => Some(statement),
            _ => None,
        })
}

fn function_form_variadic_input(form: &FunctionForm) -> FunctionVariadicInput {
    if form.magnetic_placeholder.is_some() {
        FunctionVariadicInput::Tuple
    } else if let Some(parameter) = &form.variadic_parameter {
        if parameter.tuple {
            FunctionVariadicInput::Tuple
        } else {
            FunctionVariadicInput::Separate
        }
    } else {
        FunctionVariadicInput::None
    }
}

fn function_type_fact_from_declares(
    target: &DeclaresTarget,
    specifies: Option<&DeclaresSpecifiesSection>,
    context: &TypeContext,
) -> Option<TypeFact> {
    if let Some(specifies) = specifies
        && let Some(fact) = function_type_fact_from_declares_specifies(target, specifies, context)
    {
        return Some(fact);
    }

    let DeclaresTarget::Declaration(statement) = target else {
        return None;
    };
    if statement.expansion.is_some() {
        return None;
    }
    let Some(DeclarationRelation::Is(TypeExpression::Builtin { chain, .. })) = &statement.relation
    else {
        return None;
    };
    let IsSubjectKind::Forms(forms) = &statement.subject.kind else {
        return None;
    };
    let [
        IsSubjectForm::Form(FormOrDeclaration {
            kind: FormOrDeclarationKind::FunctionDeclaration { name, form },
            ..
        }),
    ] = forms.as_slice()
    else {
        return None;
    };
    let input_names = function_form_parameters(form);
    if input_names.is_empty() {
        return None;
    }
    let specs = specifies
        .map(|s| function_type_specs_from_declares_specifies(s, context))
        .unwrap_or_default();
    let inputs = input_names
        .iter()
        .map(|param| {
            specs
                .get(param)
                .cloned()
                .unwrap_or_else(|| FunctionTypeFactSpec::Is {
                    ty: BUILTIN_ANYTHING_SIGNATURE.to_owned(),
                    signature: BUILTIN_ANYTHING_SIGNATURE.to_owned(),
                })
        })
        .collect();
    let builtin_sig = format!("\\\\{}", format_chain(chain));
    let output = FunctionTypeFactSpec::Is {
        ty: builtin_sig.clone(),
        signature: builtin_sig,
    };

    Some(TypeFact::FunctionType {
        subject: name.clone().unwrap_or_else(|| form.name.clone()),
        inputs,
        output,
        variadic_input: function_form_variadic_input(form),
    })
}

fn function_type_fact_from_declares_specifies(
    target: &DeclaresTarget,
    specifies: &DeclaresSpecifiesSection,
    context: &TypeContext,
) -> Option<TypeFact> {
    let target = described_function_target(target)?;
    for item in &specifies.arguments {
        for fact in facts_from_is_or_via_item_in_context(item, context) {
            if let TypeFact::FunctionType {
                subject,
                inputs,
                output,
                ..
            } = fact
                && context.normalize_key(&subject) == context.normalize_key(&target.subject)
                && inputs.len() == target.inputs.len()
            {
                return Some(TypeFact::FunctionType {
                    subject: target.subject,
                    inputs,
                    output,
                    variadic_input: target.variadic_input,
                });
            }
        }
    }

    let specs = function_type_specs_from_declares_specifies(specifies, context);
    let inputs = target
        .inputs
        .iter()
        .map(|name| specs.get(name).cloned())
        .collect::<Option<Vec<_>>>()?;
    let output = specs.get(&target.output).cloned()?;

    Some(TypeFact::FunctionType {
        subject: target.subject,
        inputs,
        output,
        variadic_input: target.variadic_input,
    })
}

fn described_function_target(target: &DeclaresTarget) -> Option<DescribedFunctionTarget> {
    let DeclaresTarget::Declaration(statement) = target else {
        return None;
    };

    let IsSubjectKind::Forms(forms) = &statement.subject.kind else {
        return None;
    };
    let [
        IsSubjectForm::Form(FormOrDeclaration {
            kind: FormOrDeclarationKind::FunctionDeclaration { name, form },
            ..
        }),
    ] = forms.as_slice()
    else {
        return None;
    };

    let output = statement
        .expansion
        .as_ref()
        .and_then(single_placeholder_subject_key)?;
    let inputs = function_form_parameters(form);
    if inputs.is_empty() {
        return None;
    }

    Some(DescribedFunctionTarget {
        subject: name.clone().unwrap_or_else(|| form.name.clone()),
        inputs,
        output,
        variadic_input: function_form_variadic_input(form),
    })
}

fn function_type_specs_from_declares_specifies(
    specifies: &DeclaresSpecifiesSection,
    context: &TypeContext,
) -> HashMap<String, FunctionTypeFactSpec> {
    let mut specs = HashMap::new();
    for item in &specifies.arguments {
        for fact in facts_from_is_or_via_item_in_context(item, context) {
            if let Some((subject, spec)) = function_type_spec_from_fact(&fact) {
                specs.insert(subject, spec);
            }
        }
    }
    specs
}

fn function_type_spec_from_fact(fact: &TypeFact) -> Option<(String, FunctionTypeFactSpec)> {
    match fact {
        TypeFact::Is {
            subject,
            ty,
            signature,
        } => Some((
            subject.clone(),
            FunctionTypeFactSpec::Is {
                ty: ty.clone(),
                signature: signature.clone(),
            },
        )),
        TypeFact::Spec {
            subject,
            operator,
            target,
        } => Some((
            subject.clone(),
            FunctionTypeFactSpec::Spec {
                operator: operator.clone(),
                target: target.clone(),
            },
        )),
        TypeFact::InfixSpec { .. }
        | TypeFact::RefinedIs { .. }
        | TypeFact::MemberOf { .. }
        | TypeFact::FunctionType { .. } => None,
    }
}

fn facts_from_is_or_spec(spec: &IsOrSpec) -> Vec<TypeFact> {
    match spec {
        IsOrSpec::Is(statement) => facts_from_is_statement(statement),
        IsOrSpec::Spec(statement) => vec![TypeFact::Spec {
            subject: key_for_spec_subject(&statement.subject),
            operator: statement.operator.clone(),
            target: statement.name.clone(),
        }],
    }
}

fn facts_from_declaration_statement(statement: &DeclarationStatement) -> Vec<TypeFact> {
    let Some(relation) = &statement.relation else {
        return facts_from_declaration_cast_definition(statement);
    };

    match relation {
        DeclarationRelation::Is(ty) => facts_from_declaration_is(statement, ty),
        DeclarationRelation::Spec { operator, target } => declaration_subject_keys(statement)
            .into_iter()
            .map(|subject| TypeFact::Spec {
                subject,
                operator: operator.clone(),
                target: key_for_expression(target),
            })
            .collect(),
        DeclarationRelation::InfixSpec { spec, target } => {
            let shape = shape_for_infix_spec(spec);
            let args = infix_spec_arguments(spec)
                .into_iter()
                .map(key_for_expression)
                .collect::<Vec<_>>();
            declaration_subject_keys(statement)
                .into_iter()
                .map(|subject| TypeFact::InfixSpec {
                    subject,
                    signature: shape.signature.clone(),
                    args: args.clone(),
                    target: key_for_expression(target),
                })
                .collect()
        }
    }
}

fn facts_from_declaration_statement_in_context(
    statement: &DeclarationStatement,
    context: &TypeContext,
) -> Vec<TypeFact> {
    let Some(relation) = &statement.relation else {
        return facts_from_declaration_cast_definition_in_context(statement, context);
    };

    match relation {
        DeclarationRelation::Is(ty) => facts_from_declaration_is_in_context(statement, ty, context),
        DeclarationRelation::Spec { operator, target } => declaration_subject_keys(statement)
            .into_iter()
            .map(|subject| TypeFact::Spec {
                subject,
                operator: operator.clone(),
                target: key_for_expression(target),
            })
            .collect(),
        DeclarationRelation::InfixSpec { spec, target } => {
            let active_spec = active_infix_spec(spec, context);
            let shape = shape_for_infix_spec(&active_spec);
            let args = infix_spec_arguments(&active_spec)
                .into_iter()
                .map(key_for_expression)
                .collect::<Vec<_>>();
            declaration_subject_keys(statement)
                .into_iter()
                .map(|subject| TypeFact::InfixSpec {
                    subject,
                    signature: shape.signature.clone(),
                    args: args.clone(),
                    target: key_for_expression(target),
                })
                .collect()
        }
    }
}

fn facts_from_declaration_cast_definition(statement: &DeclarationStatement) -> Vec<TypeFact> {
    let Some(definition) = &statement.definition else {
        return Vec::new();
    };
    if expression_symbol_for_name(definition).is_some() {
        return declaration_subject_keys(statement)
            .into_iter()
            .map(|subject| TypeFact::Is {
                subject,
                ty: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
                signature: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
            })
            .collect();
    }
    if expression_is_symbolic_form_of(definition) {
        return declaration_subject_keys(statement)
            .into_iter()
            .map(|subject| TypeFact::Is {
                subject,
                ty: BUILTIN_SYMBOLIC_FORM_SIGNATURE.to_owned(),
                signature: BUILTIN_SYMBOLIC_FORM_SIGNATURE.to_owned(),
            })
            .collect();
    }
    let ExpressionKind::Coercion { ty, .. } = &definition.kind else {
        return Vec::new();
    };
    declaration_subject_keys(statement)
        .into_iter()
        .filter_map(|subject| fact_from_type_key_assertion_without_context(subject, ty))
        .collect()
}

fn expression_unwrapped_name(expression: &Expression) -> Option<&str> {
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            expression_unwrapped_name(expression)
        }
        ExpressionKind::Name(name) => Some(name.as_str()),
        _ => None,
    }
}

fn name_has_builtin_type_fact(name: &str, signature: &str, context: &TypeContext) -> bool {
    let norm = context.normalize_key(name);
    context.facts.iter().any(|fact| {
        if let TypeFact::Is {
            subject,
            signature: fact_sig,
            ..
        } = fact
        {
            fact_sig == signature
                && (subject == name
                    || *subject == norm
                    || context.normalize_key(subject) == norm)
        } else {
            false
        }
    })
}

fn facts_from_declaration_cast_definition_in_context(
    statement: &DeclarationStatement,
    context: &TypeContext,
) -> Vec<TypeFact> {
    let Some(definition) = &statement.definition else {
        return Vec::new();
    };
    if expression_symbol_for_name(definition).is_some()
        || expression_unwrapped_name(definition).is_some_and(|name| {
            context.resolve_symbol_target(name).is_some()
                || name_has_builtin_type_fact(name, BUILTIN_SYMBOL_SIGNATURE, context)
        })
    {
        return declaration_subject_keys(statement)
            .into_iter()
            .map(|subject| TypeFact::Is {
                subject,
                ty: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
                signature: BUILTIN_SYMBOL_SIGNATURE.to_owned(),
            })
            .collect();
    }
    if expression_is_symbolic_form_of(definition)
        || expression_unwrapped_name(definition)
            .is_some_and(|name| name_has_builtin_type_fact(name, BUILTIN_SYMBOLIC_FORM_SIGNATURE, context))
    {
        return declaration_subject_keys(statement)
            .into_iter()
            .map(|subject| TypeFact::Is {
                subject,
                ty: BUILTIN_SYMBOLIC_FORM_SIGNATURE.to_owned(),
                signature: BUILTIN_SYMBOLIC_FORM_SIGNATURE.to_owned(),
            })
            .collect();
    }
    if let Some(arg) = expression_value_for_arg(definition) {
        let target_name = match arg {
            ValueForArg::SymbolFor(name) => Some(name),
            ValueForArg::Name(sym) => context.resolve_symbol_target(&sym),
        };
        if let Some(target_name) = target_name {
            let target_norm = context.normalize_key(&target_name);
            let target_facts: Vec<TypeFact> = context
                .facts
                .iter()
                .filter(|fact| {
                    let subj = fact_subject(fact);
                    subj == target_name
                        || subj == target_norm
                        || context.normalize_key(subj) == target_norm
                })
                .cloned()
                .collect();
            let mut result = Vec::new();
            for subject in declaration_subject_keys(statement) {
                result.extend(rebind_result_fact_subjects(
                    target_facts.clone(),
                    &subject,
                    context,
                ));
            }
            return result;
        }
    }
    let ExpressionKind::Coercion { ty, .. } = &definition.kind else {
        return Vec::new();
    };
    declaration_subject_keys(statement)
        .into_iter()
        .filter_map(|subject| fact_from_type_key_assertion(subject, ty, context))
        .collect()
}

fn facts_from_declaration_is(
    statement: &DeclarationStatement,
    ty: &TypeExpression,
) -> Vec<TypeFact> {
    if let Some(facts) = literal_type_facts_from_is_subject(&statement.subject, ty) {
        return facts;
    }

    if let TypeExpression::Function(function_type) = ty {
        let (Some(inputs), Some(output)) = (
            function_type_inputs_as_facts(function_type),
            function_type_spec_as_fact(&function_type.output),
        ) else {
            return Vec::new();
        };
        return declaration_subject_keys(statement)
            .into_iter()
            .map(|subject| TypeFact::FunctionType {
                subject,
                inputs: inputs.clone(),
                output: output.clone(),
                variadic_input: FunctionVariadicInput::None,
            })
            .collect();
    }

    if let TypeExpression::RefinedCommand(command) = ty {
        return declaration_subject_keys(statement)
            .into_iter()
            .map(|subject| refined_fact_from_command(subject, command))
            .collect();
    }

    let Some((ty, signature)) = key_for_type_expression(ty) else {
        return Vec::new();
    };
    declaration_subject_keys(statement)
        .into_iter()
        .map(|subject| TypeFact::Is {
            subject,
            ty: ty.clone(),
            signature: signature.clone(),
        })
        .collect()
}

fn facts_from_declaration_is_in_context(
    statement: &DeclarationStatement,
    ty: &TypeExpression,
    context: &TypeContext,
) -> Vec<TypeFact> {
    if let Some(facts) = literal_type_facts_from_is_subject(&statement.subject, ty) {
        return facts
            .iter()
            .map(|fact| context.normalize_fact(fact))
            .collect();
    }

    if let TypeExpression::Function(function_type) = ty {
        let (Some(inputs), Some(output)) = (
            function_type_inputs_as_facts(function_type),
            function_type_spec_as_fact(&function_type.output),
        ) else {
            return Vec::new();
        };
        return declaration_subject_keys(statement)
            .into_iter()
            .map(|subject| TypeFact::FunctionType {
                subject,
                inputs: inputs.clone(),
                output: output.clone(),
                variadic_input: FunctionVariadicInput::None,
            })
            .collect();
    }

    if let TypeExpression::RefinedCommand(command) = ty {
        let active_command = active_refined_command_expression(command, context);
        return declaration_subject_keys(statement)
            .into_iter()
            .map(|subject| refined_fact_from_command(subject, &active_command))
            .collect();
    }

    let Some((ty, signature)) = key_for_type_expression_in_context(ty, context) else {
        return Vec::new();
    };
    declaration_subject_keys(statement)
        .into_iter()
        .map(|subject| TypeFact::Is {
            subject,
            ty: ty.clone(),
            signature: signature.clone(),
        })
        .collect()
}

fn declaration_substitution(statement: &DeclarationStatement) -> Option<(String, String)> {
    let definition = statement.definition.as_ref()?;
    let left = if is_single_function_declaration(&statement.subject) {
        statement
            .expansion
            .as_ref()
            .and_then(single_placeholder_subject_key)
            .unwrap_or_else(|| primary_subject_key(&statement.subject))
    } else {
        primary_subject_key(&statement.subject)
    };
    Some((left, key_for_expression(definition)))
}

fn facts_from_is_statement(statement: &IsStatement) -> Vec<TypeFact> {
    if let Some(facts) = literal_type_facts_from_is_subject(&statement.subject, &statement.ty) {
        return facts;
    }

    if let TypeExpression::Function(function_type) = &statement.ty {
        let (Some(inputs), Some(output)) = (
            function_type_inputs_as_facts(function_type),
            function_type_spec_as_fact(&function_type.output),
        ) else {
            return Vec::new();
        };
        return subject_keys_for_is_subject(&statement.subject)
            .into_iter()
            .map(|subject| TypeFact::FunctionType {
                subject,
                inputs: inputs.clone(),
                output: output.clone(),
                variadic_input: FunctionVariadicInput::None,
            })
            .collect();
    }

    if let TypeExpression::RefinedCommand(command) = &statement.ty {
        return subject_keys_for_is_subject(&statement.subject)
            .into_iter()
            .map(|subject| refined_fact_from_command(subject, command))
            .collect();
    }

    let Some((ty, signature)) = key_for_type_expression(&statement.ty) else {
        return Vec::new();
    };
    subject_keys_for_is_subject(&statement.subject)
        .into_iter()
        .map(|subject| TypeFact::Is {
            subject,
            ty: ty.clone(),
            signature: signature.clone(),
        })
        .collect()
}

fn literal_type_facts_from_is_subject(
    subject: &IsSubject,
    ty: &TypeExpression,
) -> Option<Vec<TypeFact>> {
    if !matches!(ty, TypeExpression::Tuple(_) | TypeExpression::Set(_)) {
        return None;
    }
    let pattern = literal_type_subject(subject)?;
    literal_type_facts(&pattern, ty)
}

fn literal_type_subject(subject: &IsSubject) -> Option<LiteralTypeSubject> {
    match &subject.kind {
        IsSubjectKind::Forms(forms) if forms.len() == 1 => match &forms[0] {
            IsSubjectForm::Form(form) => Some(literal_type_subject_from_form(form)),
            IsSubjectForm::PlaceholderForm(form) => {
                Some(LiteralTypeSubject::Leaf(key_for_placeholder_form(form)))
            }
            IsSubjectForm::Variadic(variadic) => {
                Some(LiteralTypeSubject::Leaf(key_for_variadic_parameter(variadic)))
            }
        },
        IsSubjectKind::Operator(operator) => Some(LiteralTypeSubject::Leaf(operator.text.clone())),
        _ => None,
    }
}

fn literal_type_subject_from_form(form: &FormOrDeclaration) -> LiteralTypeSubject {
    match &form.kind {
        FormOrDeclarationKind::TupleDeclaration { form, .. } => LiteralTypeSubject::Tuple(
            form.elements
                .iter()
                .map(|element| match element {
                    TupleFormElement::Form(form) => literal_type_subject_from_form(form),
                    TupleFormElement::Operator(operator) => {
                        LiteralTypeSubject::Leaf(operator.text.clone())
                    }
                })
                .collect(),
        ),
        FormOrDeclarationKind::SetDeclaration { form, .. } => {
            LiteralTypeSubject::Set(Box::new(literal_type_subject_from_set_target(&form.target)))
        }
        _ => LiteralTypeSubject::Leaf(
            primary_form_name(form).unwrap_or_else(|| key_for_form_or_declaration(form)),
        ),
    }
}

fn literal_type_subject_from_set_target(target: &SetTarget) -> LiteralTypeSubject {
    match &target.kind {
        SetTargetKind::Name(name) => LiteralTypeSubject::Leaf(name.clone()),
        SetTargetKind::PlaceholderForm(form) => {
            LiteralTypeSubject::Leaf(key_for_placeholder_form(form))
        }
        SetTargetKind::Expression { .. } => LiteralTypeSubject::Leaf(key_for_set_target(target)),
        SetTargetKind::Alias { target, .. } | SetTargetKind::Introduction { target, .. } => {
            literal_type_subject_from_set_target(target)
        }
        SetTargetKind::Function { .. } => LiteralTypeSubject::Leaf(key_for_set_target(target)),
        SetTargetKind::Tuple(elements) => LiteralTypeSubject::Tuple(
            elements
                .iter()
                .map(|element| match element {
                    SetTargetElement::Target(target) => {
                        literal_type_subject_from_set_target(target)
                    }
                    SetTargetElement::Operator(operator) => {
                        LiteralTypeSubject::Leaf(operator.text.clone())
                    }
                })
                .collect(),
        ),
    }
}

fn literal_type_facts(subject: &LiteralTypeSubject, ty: &TypeExpression) -> Option<Vec<TypeFact>> {
    match (subject, ty) {
        (LiteralTypeSubject::Tuple(subjects), TypeExpression::Tuple(tuple))
            if subjects.len() == tuple.elements.len() =>
        {
            let mut facts = Vec::new();
            for (subject, spec) in subjects.iter().zip(&tuple.elements) {
                facts.extend(literal_type_spec_facts(subject, spec)?);
            }
            Some(facts)
        }
        (LiteralTypeSubject::Set(subject), TypeExpression::Set(set)) => match &set.element {
            SetTypeElement::Spec(spec) => literal_type_spec_facts(subject, spec),
            SetTypeElement::Tuple(tuple) => {
                let LiteralTypeSubject::Tuple(subjects) = subject.as_ref() else {
                    return None;
                };
                if subjects.len() != tuple.elements.len() {
                    return None;
                }
                let mut facts = Vec::new();
                for (subject, spec) in subjects.iter().zip(&tuple.elements) {
                    facts.extend(literal_type_spec_facts(subject, spec)?);
                }
                Some(facts)
            }
        },
        _ => None,
    }
}

fn literal_type_spec_facts(
    subject: &LiteralTypeSubject,
    spec: &FunctionTypeSpec,
) -> Option<Vec<TypeFact>> {
    if let FunctionTypeSpecKind::Is(ty) = &spec.kind
        && matches!(
            ty.as_ref(),
            TypeExpression::Tuple(_) | TypeExpression::Set(_)
        )
    {
        return literal_type_facts(subject, ty);
    }
    let LiteralTypeSubject::Leaf(subject) = subject else {
        return None;
    };
    let spec = function_type_spec_as_fact(spec)?;
    Some(vec![instantiate_function_type_spec(&spec, subject)])
}

fn fact_from_expression(expression: &Expression) -> Option<TypeFact> {
    match &expression.kind {
        ExpressionKind::IsType { subject, ty } => fact_from_type_assertion(subject, ty),
        ExpressionKind::SpecStatement(statement) => Some(TypeFact::Spec {
            subject: key_for_expression(&statement.subject),
            operator: statement.operator.clone(),
            target: statement.name.clone(),
        }),
        ExpressionKind::SpecStatementExpr {
            subject,
            operator,
            target,
        } => Some(TypeFact::Spec {
            subject: key_for_expression(subject),
            operator: operator.clone(),
            target: key_for_expression(target),
        }),
        ExpressionKind::Satisfies { subject, spec } => fact_from_satisfies(subject, spec),
        ExpressionKind::InfixSpecStatement { left, spec, right } if !spec.predicate => {
            fact_from_infix_spec_statement(left, spec, right)
        }
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => Some(TypeFact::MemberOf {
            subject: key_for_expression(subject),
            collection: key_for_expression(collection),
        }),
        ExpressionKind::IsRefinedPredicate { subject, command } => Some(refined_fact_from_command(
            key_for_expression(subject),
            command,
        )),
        ExpressionKind::Coercion {
            value: expression,
            ty,
            ..
        } => fact_from_type_assertion(expression, ty),
        _ => None,
    }
}

/// The specification a `satisfies` expression's right-hand side denotes, if it is
/// a concrete spec literal, with its `_` placeholder replaced by `subject`.
/// Returns `None` for an abstract spec (e.g. a `\\specification` parameter), which
/// stays inert until instantiated.
fn fact_from_satisfies(subject: &Expression, spec: &Expression) -> Option<TypeFact> {
    let literal = spec_literal_of(spec)?;
    let base = fact_from_spec_literal(literal)?;
    let substitutions = HashMap::from([("_".to_owned(), key_for_expression(subject))]);
    Some(substitute_fact(&base, &substitutions))
}

/// Peels `Grouped`/`Labeled` wrappers to find a spec literal.
fn spec_literal_of(expression: &Expression) -> Option<&SpecLiteral> {
    match &expression.kind {
        ExpressionKind::SpecLiteral(literal) => Some(literal),
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            spec_literal_of(expression)
        }
        _ => None,
    }
}

/// The fact a spec literal asserts about its `_` placeholder (subject key `"_"`).
fn fact_from_spec_literal(literal: &SpecLiteral) -> Option<TypeFact> {
    match &literal.form {
        SpecLiteralForm::Is(ty) => {
            let (ty_key, signature) = key_for_type_expression(ty)?;
            Some(TypeFact::Is {
                subject: "_".to_owned(),
                ty: ty_key,
                signature,
            })
        }
        SpecLiteralForm::Spec { operator, target } => Some(TypeFact::Spec {
            subject: "_".to_owned(),
            operator: operator.clone(),
            target: key_for_expression(target),
        }),
    }
}

fn fact_from_expression_in_context(
    expression: &Expression,
    context: &TypeContext,
) -> Option<TypeFact> {
    match &expression.kind {
        ExpressionKind::IsType { subject, ty } => {
            fact_from_type_assertion_in_context(subject, ty, context)
        }
        ExpressionKind::SpecStatement(statement) => Some(TypeFact::Spec {
            subject: key_for_expression(&statement.subject),
            operator: statement.operator.clone(),
            target: statement.name.clone(),
        }),
        ExpressionKind::SpecStatementExpr {
            subject,
            operator,
            target,
        } => Some(TypeFact::Spec {
            subject: context.normalize_key(&key_for_expression(subject)),
            operator: operator.clone(),
            target: context.normalize_key(&key_for_expression(target)),
        }),
        ExpressionKind::Satisfies { subject, spec } => {
            fact_from_satisfies(subject, spec).map(|fact| context.normalize_fact(&fact))
        }
        ExpressionKind::InfixSpecStatement { left, spec, right } if !spec.predicate => {
            fact_from_infix_spec_statement_in_context(left, spec, right, context)
        }
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => Some(TypeFact::MemberOf {
            subject: context.normalize_key(&key_for_expression(subject)),
            collection: context.normalize_key(&key_for_expression(collection)),
        }),
        ExpressionKind::IsRefinedPredicate { subject, command } => {
            let active_command = active_refined_command_expression(command, context);
            Some(refined_fact_from_command(
                key_for_expression(subject),
                &active_command,
            ))
        }
        ExpressionKind::Coercion {
            value: expression,
            ty,
            ..
        } => fact_from_type_assertion_in_context(expression, ty, context),
        _ => None,
    }
}

fn fact_from_infix_spec_statement(
    left: &Expression,
    spec: &InfixSpec,
    right: &Expression,
) -> Option<TypeFact> {
    let shape = shape_for_infix_spec(spec);
    Some(TypeFact::InfixSpec {
        subject: key_for_expression(left),
        signature: shape.signature,
        args: infix_spec_arguments(spec)
            .into_iter()
            .map(key_for_expression)
            .collect(),
        target: key_for_expression(right),
    })
}

fn fact_from_infix_spec_statement_in_context(
    left: &Expression,
    spec: &InfixSpec,
    right: &Expression,
    context: &TypeContext,
) -> Option<TypeFact> {
    let active_spec = active_infix_spec(spec, context);
    let shape = shape_for_infix_spec(&active_spec);
    Some(TypeFact::InfixSpec {
        subject: key_for_expression(left),
        signature: shape.signature,
        args: infix_spec_arguments(&active_spec)
            .into_iter()
            .map(key_for_expression)
            .collect(),
        target: key_for_expression(right),
    })
}

fn fact_from_type_assertion(subject: &Expression, ty: &TypeExpression) -> Option<TypeFact> {
    if let TypeExpression::Function(function_type) = ty {
        let inputs = function_type_inputs_as_facts(function_type)?;
        let output = function_type_spec_as_fact(&function_type.output)?;
        return Some(TypeFact::FunctionType {
            subject: key_for_expression(subject),
            inputs,
            output,
            variadic_input: FunctionVariadicInput::None,
        });
    }

    if let TypeExpression::RefinedCommand(command) = ty {
        return Some(refined_fact_from_command(
            key_for_expression(subject),
            command,
        ));
    }

    let (ty, signature) = key_for_type_expression(ty)?;
    Some(TypeFact::Is {
        subject: key_for_expression(subject),
        ty,
        signature,
    })
}

fn fact_from_type_assertion_in_context(
    subject: &Expression,
    ty: &TypeExpression,
    context: &TypeContext,
) -> Option<TypeFact> {
    if let TypeExpression::Function(function_type) = ty {
        let inputs = function_type_inputs_as_facts(function_type)?;
        let output = function_type_spec_as_fact(&function_type.output)?;
        return Some(TypeFact::FunctionType {
            subject: key_for_expression(subject),
            inputs,
            output,
            variadic_input: FunctionVariadicInput::None,
        });
    }

    if let TypeExpression::RefinedCommand(command) = ty {
        let active_command = active_refined_command_expression(command, context);
        return Some(refined_fact_from_command(
            key_for_expression(subject),
            &active_command,
        ));
    }

    let (ty, signature) = key_for_type_expression_in_context(ty, context)?;
    Some(TypeFact::Is {
        subject: key_for_expression(subject),
        ty,
        signature,
    })
}

fn fact_from_type_key_assertion_without_context(
    subject: String,
    ty: &TypeExpression,
) -> Option<TypeFact> {
    if let TypeExpression::Function(function_type) = ty {
        let inputs = function_type_inputs_as_facts(function_type)?;
        let output = function_type_spec_as_fact(&function_type.output)?;
        return Some(TypeFact::FunctionType {
            subject,
            inputs,
            output,
            variadic_input: FunctionVariadicInput::None,
        });
    }

    if let TypeExpression::RefinedCommand(command) = ty {
        return Some(refined_fact_from_command(subject, command));
    }

    let (ty, signature) = key_for_type_expression(ty)?;
    Some(TypeFact::Is {
        subject,
        ty,
        signature,
    })
}

fn fact_from_type_key_assertion(
    subject: String,
    ty: &TypeExpression,
    context: &TypeContext,
) -> Option<TypeFact> {
    if let TypeExpression::Function(function_type) = ty {
        let inputs = function_type_inputs_as_facts(function_type)?;
        let output = function_type_spec_as_fact(&function_type.output)?;
        return Some(TypeFact::FunctionType {
            subject,
            inputs,
            output,
            variadic_input: FunctionVariadicInput::None,
        });
    }

    if let TypeExpression::RefinedCommand(command) = ty {
        let active_command = active_refined_command_expression(command, context);
        return Some(refined_fact_from_command(subject, &active_command));
    }

    let (ty, signature) = key_for_type_expression_in_context(ty, context)?;
    Some(TypeFact::Is {
        subject,
        ty,
        signature,
    })
}

fn refined_fact_from_command(subject: String, command: &RefinedCommandExpression) -> TypeFact {
    TypeFact::RefinedIs {
        subject,
        ty: key_for_refined_command_expression(command),
        signature: shape_for_refined_command_expression(command).signature,
        base_ty: key_for_refined_command_base(command),
        base_signature: shape_for_refined_command_base(command).signature,
    }
}

fn function_type_inputs_as_facts(
    function_type: &FunctionType,
) -> Option<Vec<FunctionTypeFactSpec>> {
    function_type
        .inputs
        .iter()
        .map(function_type_spec_as_fact)
        .collect()
}

fn function_type_spec_as_fact(spec: &FunctionTypeSpec) -> Option<FunctionTypeFactSpec> {
    match &spec.kind {
        FunctionTypeSpecKind::Is(ty) => {
            let (ty, signature) = key_for_type_expression(ty)?;
            Some(FunctionTypeFactSpec::Is { ty, signature })
        }
        FunctionTypeSpecKind::Spec { operator, target } => Some(FunctionTypeFactSpec::Spec {
            operator: operator.clone(),
            target: key_for_expression(target),
        }),
    }
}

fn header_when_parameters(header: &CommandHeader) -> WhenParameters {
    let mut parameters = WhenParameters::default();
    collect_header_form_parameters(header, &mut parameters);
    parameters
}

fn collect_header_form_parameters(header: &CommandHeader, parameters: &mut WhenParameters) {
    match header {
        CommandHeader::Command(command) => {
            collect_curly_heading_parameters(&command.head_args, parameters);
            collect_tail_parameters(&command.tail, parameters);
        }
        CommandHeader::Infix(command) => {
            if command.left_placeholder {
                allow_optional_form_when_parameter(command.left.as_ref(), parameters);
            } else {
                require_optional_form_when_parameter(command.left.as_ref(), parameters);
            }
            collect_curly_heading_parameters(&command.head_args, parameters);
            collect_tail_parameters(&command.tail, parameters);
            if command.right_placeholder {
                allow_optional_form_when_parameter(command.right.as_ref(), parameters);
            } else {
                require_optional_form_when_parameter(command.right.as_ref(), parameters);
            }
        }
        CommandHeader::InfixSpec(spec) => {
            require_form_when_parameter(&spec.left, parameters);
            if let Some(refinement) = &spec.refinement {
                for part in &refinement.parts {
                    collect_tail_parameters(&part.tail, parameters);
                }
            }
            collect_curly_heading_parameters(&spec.head_args, parameters);
            collect_tail_parameters(&spec.tail, parameters);
            require_form_when_parameter(&spec.right, parameters);
        }
        CommandHeader::Refined(command) => {
            for part in &command.parts {
                collect_tail_parameters(&part.tail, parameters);
            }
            collect_curly_heading_parameters(&command.head_args, parameters);
            collect_tail_parameters(&command.tail, parameters);
        }
    }
}

fn collect_curly_heading_parameters(groups: &[CurlyHeadingArgs], parameters: &mut WhenParameters) {
    for group in groups {
        if let Some(variadic) = &group.variadic {
            parameters.require(variadic.name.clone());
            for name in variadic.index.iter().chain(variadic.length.iter()) {
                parameters.allow(name.clone());
            }
            if let Some(dimensions) = &variadic.dimensions {
                for name in [
                    Some(&dimensions.row_index),
                    Some(&dimensions.column_index),
                    dimensions.row_length.as_ref(),
                    dimensions.column_length.as_ref(),
                ]
                .into_iter()
                .flatten()
                {
                    parameters.allow(name.clone());
                }
            }
        }
        for form in &group.forms {
            require_form_when_parameter(form, parameters);
        }
    }
}

fn header_variadic_parameters(header: &CommandHeader) -> Vec<&VariadicParameter> {
    fn collect<'a>(groups: &'a [CurlyHeadingArgs], out: &mut Vec<&'a VariadicParameter>) {
        out.extend(groups.iter().filter_map(|group| group.variadic.as_ref()));
    }
    fn collect_tail<'a>(parts: &'a [CommandHeaderTailPart], out: &mut Vec<&'a VariadicParameter>) {
        for part in parts {
            collect(&part.args, out);
        }
    }

    let mut result = Vec::new();
    match header {
        CommandHeader::Command(command) => {
            collect(&command.head_args, &mut result);
            collect_tail(&command.tail, &mut result);
        }
        CommandHeader::Infix(command) => {
            collect(&command.head_args, &mut result);
            collect_tail(&command.tail, &mut result);
        }
        CommandHeader::InfixSpec(spec) => {
            if let Some(refinement) = &spec.refinement {
                for part in &refinement.parts {
                    collect_tail(&part.tail, &mut result);
                }
            }
            collect(&spec.head_args, &mut result);
            collect_tail(&spec.tail, &mut result);
        }
        CommandHeader::Refined(command) => {
            for part in &command.parts {
                collect_tail(&part.tail, &mut result);
            }
            collect(&command.head_args, &mut result);
            collect_tail(&command.tail, &mut result);
        }
    }
    result
}

fn variadic_parameter_auxiliary_names(parameter: &VariadicParameter) -> Vec<String> {
    let mut names = parameter
        .index
        .iter()
        .chain(parameter.length.iter())
        .cloned()
        .collect::<Vec<_>>();
    if let Some(dimensions) = &parameter.dimensions {
        names.push(dimensions.row_index.clone());
        names.push(dimensions.column_index.clone());
        names.extend(dimensions.row_length.iter().cloned());
        names.extend(dimensions.column_length.iter().cloned());
    }
    names
}

/// Every parameter form appearing in a command header (curly-brace groups, tail
/// parts, and infix left/right operands).
fn header_parameter_forms(header: &CommandHeader) -> Vec<&FormOrDeclaration> {
    let mut forms = Vec::new();
    match header {
        CommandHeader::Command(command) => {
            collect_curly_parameter_forms(&command.head_args, &mut forms);
            collect_tail_parameter_forms(&command.tail, &mut forms);
        }
        CommandHeader::Infix(command) => {
            if let Some(left) = command.left.as_ref() {
                forms.push(left);
            }
            collect_curly_parameter_forms(&command.head_args, &mut forms);
            collect_tail_parameter_forms(&command.tail, &mut forms);
            if let Some(right) = command.right.as_ref() {
                forms.push(right);
            }
        }
        CommandHeader::InfixSpec(spec) => {
            forms.push(&spec.left);
            if let Some(refinement) = &spec.refinement {
                for part in &refinement.parts {
                    collect_tail_parameter_forms(&part.tail, &mut forms);
                }
            }
            collect_curly_parameter_forms(&spec.head_args, &mut forms);
            collect_tail_parameter_forms(&spec.tail, &mut forms);
            forms.push(&spec.right);
        }
        CommandHeader::Refined(command) => {
            for part in &command.parts {
                collect_tail_parameter_forms(&part.tail, &mut forms);
            }
            collect_curly_parameter_forms(&command.head_args, &mut forms);
            collect_tail_parameter_forms(&command.tail, &mut forms);
        }
    }
    forms
}

fn collect_curly_parameter_forms<'a>(
    groups: &'a [CurlyHeadingArgs],
    out: &mut Vec<&'a FormOrDeclaration>,
) {
    for group in groups {
        for form in &group.forms {
            out.push(form);
        }
    }
}

fn collect_tail_parameter_forms<'a>(
    parts: &'a [CommandHeaderTailPart],
    out: &mut Vec<&'a FormOrDeclaration>,
) {
    for part in parts {
        for group in &part.args {
            for form in &group.forms {
                out.push(form);
            }
        }
    }
}

/// The type signature declared for `name` by an `is` fact currently in context,
/// e.g. `\magma` for a parameter `M` with `M is \magma`.
fn declared_type_signature(name: &str, context: &TypeContext) -> Option<String> {
    context.facts.iter().find_map(|fact| match fact {
        TypeFact::Is {
            subject, signature, ..
        } if subject == name => Some(signature.clone()),
        _ => None,
    })
}

/// Binds the components of a destructuring parameter `M ::= (X, *)` by copying
/// the component type facts from `M`'s type (looked up in the registry) with the
/// type's own subject and component names substituted by the local ones. This is
/// what lets `\magma.element:of{M ::= (X, *)}` know `X is \set` and
/// `* is \binary.operation:on{M}` without a separate `when:` entry.
fn assume_destructured_parameter_components(
    header: &CommandHeader,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    for parameter in destructured_parameters(header, context) {
        bind_destructured_parameter(&parameter, context, registry);
    }
}

/// Records a destructured parameter's components in `context`: declares each
/// component name, adds its type facts (resolved lazily from the parameter's
/// type), and remembers the component list so member access (`M.*`) can reach
/// them.
fn bind_destructured_parameter(
    parameter: &DestructuredParameter,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    context.declare_name(parameter.name.clone());
    for component in &parameter.components {
        context.declare_name(component.clone());
    }
    for fact in destructured_parameter_component_facts(parameter, context, registry) {
        context.add_fact(fact);
    }
    context.add_destructured_components(parameter.name.clone(), parameter.components.clone());
}

/// Positionally maps the parameter's type's component types onto the local
/// component names (substituting that type's subject by the parameter name), so
/// `{M ::= (X, *)}` with `M is \magma` gives `X is \set`, `* is \binary.operation:on{M}`.
fn destructured_parameter_component_facts(
    parameter: &DestructuredParameter,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    component_type_facts_for_signature(
        &parameter.type_signature,
        &parameter.name,
        &parameter.components,
        context,
        registry,
    )
}

fn component_type_facts_for_signature(
    signature: &str,
    subject: &str,
    component_names: &[String],
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<TypeFact> {
    if let Some(info) = registry.type_infos.get(signature) {
        if !info.component_types.is_empty() {
            return instantiate_component_type_facts(info, subject, component_names, context);
        }
        if signature_has_kind(signature, DefinitionKind::Equivalent, registry) {
            for class in &registry.equivalence_classes {
                if class.member(signature).is_none() {
                    continue;
                }
                for member in &class.members {
                    if member.signature == signature {
                        continue;
                    }
                    if let Some(member_info) = registry.type_infos.get(&member.signature)
                        && !member_info.component_types.is_empty()
                    {
                        return instantiate_component_type_facts(
                            member_info,
                            subject,
                            component_names,
                            context,
                        );
                    }
                }
            }
        }
        return Vec::new();
    }

    let Some(segments) = split_refined_key(signature) else {
        return Vec::new();
    };
    if segments.len() < 2 {
        return Vec::new();
    }
    let last = segments.len() - 1;
    let base_sig = format!("\\{}", segments[last]);
    let Some(base_info) = registry.type_infos.get(&base_sig) else {
        return Vec::new();
    };
    if base_info.component_types.is_empty() {
        return Vec::new();
    }

    let mut facts = instantiate_component_type_facts(base_info, subject, component_names, context);
    for segment in &segments[..last] {
        let direct_sig = format!("\\{segment}::{}", segments[last]);
        let part_info = registry.type_infos.get(&direct_sig).or_else(|| {
            resolve_inherited_refinement_definition(&base_sig, segment, registry)
                .and_then(|(_, def)| registry.type_infos.get(&def.shape.signature))
        });
        if let Some(part_info) = part_info
            && !part_info.component_refinements.is_empty()
            && part_info.component_types.len() == base_info.component_types.len()
        {
            let mut substitutions = HashMap::new();
            if let Some(owner_subject) = part_info
                .described
                .as_ref()
                .or(part_info.defined_subject.as_ref())
            {
                substitutions.insert(owner_subject.clone(), subject.to_owned());
            }
            for (index, fact) in part_info.component_types.iter().enumerate() {
                if let Some(local) = component_names.get(index) {
                    substitutions.insert(fact_subject(fact).to_owned(), local.clone());
                }
            }
            for refinement in &part_info.component_refinements {
                let instantiated = context.normalize_fact(&substitute_fact(refinement, &substitutions));
                if !facts.contains(&instantiated) {
                    facts.push(instantiated);
                }
            }
        }
    }
    facts
}

fn instantiate_component_type_facts(
    info: &DefinitionTypeInfo,
    subject: &str,
    component_names: &[String],
    context: &TypeContext,
) -> Vec<TypeFact> {
    let mut substitutions = HashMap::new();
    if let Some(owner_subject) = info.described.as_ref().or(info.defined_subject.as_ref()) {
        substitutions.insert(owner_subject.clone(), subject.to_owned());
    }
    for (index, fact) in info.component_types.iter().enumerate() {
        if let Some(local) = component_names.get(index) {
            substitutions.insert(fact_subject(fact).to_owned(), local.clone());
        }
    }
    info.component_types
        .iter()
        .chain(&info.component_refinements)
        .map(|fact| context.normalize_fact(&substitute_fact(fact, &substitutions)))
        .collect()
}

/// The destructuring parameters of a header (`{M ::= (X, *)}`), each recorded with
/// its component names and the signature of its declared type. Order-independent:
/// component types are resolved later from that type (see
/// `destructured_parameter_component_facts`).
fn destructured_parameters(
    header: &CommandHeader,
    context: &TypeContext,
) -> Vec<DestructuredParameter> {
    let mut result = Vec::new();
    for form in header_parameter_forms(header) {
        let FormOrDeclarationKind::TupleDeclaration {
            name: Some(name),
            form: tuple,
        } = &form.kind
        else {
            continue;
        };
        let Some(type_signature) = declared_type_signature(name, context) else {
            continue;
        };
        result.push(DestructuredParameter {
            name: name.clone(),
            components: tuple_form_component_names(tuple),
            type_signature,
        });
    }
    result
}

fn collect_tail_parameters(parts: &[CommandHeaderTailPart], parameters: &mut WhenParameters) {
    for part in parts {
        for group in &part.args {
            if let Some(variadic) = &group.variadic {
                if part.optional {
                    parameters.allow(variadic.name.clone());
                } else {
                    parameters.require(variadic.name.clone());
                }
                for name in variadic_parameter_auxiliary_names(variadic) {
                    parameters.allow(name);
                }
            }
        }
    }
    for form in parts
        .iter()
        .flat_map(|part| part.args.iter().map(move |group| (part.optional, group)))
        .flat_map(|(optional, group)| group.forms.iter().map(move |form| (optional, form)))
    {
        let (optional, form) = form;
        if optional {
            allow_form_when_parameter(form, parameters);
        } else {
            require_form_when_parameter(form, parameters);
        }
    }
}

fn require_optional_form_when_parameter(
    form: Option<&FormOrDeclaration>,
    parameters: &mut WhenParameters,
) {
    if let Some(form) = form {
        require_form_when_parameter(form, parameters);
    }
}

fn allow_optional_form_when_parameter(
    form: Option<&FormOrDeclaration>,
    parameters: &mut WhenParameters,
) {
    if let Some(form) = form {
        allow_form_when_parameter(form, parameters);
    }
}

fn require_form_when_parameter(form: &FormOrDeclaration, parameters: &mut WhenParameters) {
    // A mapping-parameter selector (`f.x_`, `f.u?_`, or a variadic subset) is
    // bound by the associated mapping form in the header. It remains an allowed
    // `when:` subject for an optional refinement, but it does not need a
    // separate type requirement of its own.
    if matches!(form.kind, FormOrDeclarationKind::MappingParameter { .. }) {
        allow_form_when_parameter(form, parameters);
        return;
    }
    // A named destructuring parameter `M ::= (X, *)` requires only `M`; its
    // components are typed from `M`'s type, so they are allowed (a `when:` entry
    // may still refine them) but not independently required.
    if let FormOrDeclarationKind::TupleDeclaration {
        name: Some(name),
        form: tuple,
    } = &form.kind
    {
        parameters.require(name.clone());
        let mut components = HashSet::new();
        collect_tuple_form_when_parameters(tuple, &mut components);
        for component in components {
            parameters.allow(component);
        }
        return;
    }
    for parameter in form_when_parameter_names(form) {
        parameters.require(parameter);
    }
}

fn allow_form_when_parameter(form: &FormOrDeclaration, parameters: &mut WhenParameters) {
    for parameter in form_when_parameter_names(form) {
        parameters.allow(parameter);
    }
}

fn form_when_parameter_names(form: &FormOrDeclaration) -> HashSet<String> {
    let mut parameters = HashSet::new();
    if let Some(name) = primary_form_name(form) {
        parameters.insert(name);
    }
    if let FormOrDeclarationKind::TupleDeclaration { form, .. } = &form.kind {
        collect_tuple_form_when_parameters(form, &mut parameters);
    }
    parameters
}

fn collect_tuple_form_when_parameters(form: &TupleForm, parameters: &mut HashSet<String>) {
    for element in &form.elements {
        match element {
            TupleFormElement::Form(form) => {
                if let FormOrDeclarationKind::TupleDeclaration { name: None, form } = &form.kind {
                    collect_tuple_form_when_parameters(form, parameters);
                } else if let Some(name) = primary_form_name(form) {
                    parameters.insert(name);
                } else {
                    parameters.insert(key_for_form_or_declaration(form));
                }
            }
            TupleFormElement::Operator(operator) => {
                parameters.insert(operator.text.clone());
            }
        }
    }
}

fn subject_keys_for_is_subject(subject: &IsSubject) -> Vec<String> {
    match &subject.kind {
        IsSubjectKind::Forms(forms) => forms
            .iter()
            .map(|form| match form {
                IsSubjectForm::Form(form) => key_for_form_or_declaration(form),
                IsSubjectForm::PlaceholderForm(form) => key_for_placeholder_form(form),
                IsSubjectForm::Variadic(variadic) => key_for_variadic_parameter(variadic),
            })
            .collect(),
        IsSubjectKind::Operator(operator) => vec![operator.text.clone()],
    }
}

fn declaration_subject_keys(statement: &DeclarationStatement) -> Vec<String> {
    match &statement.subject.kind {
        IsSubjectKind::Forms(forms) => forms
            .iter()
            .map(|form| match form {
                IsSubjectForm::Form(form) => {
                    primary_form_name(form).unwrap_or_else(|| key_for_form_or_declaration(form))
                }
                IsSubjectForm::PlaceholderForm(form) => key_for_placeholder_form(form),
                IsSubjectForm::Variadic(variadic) => key_for_variadic_parameter(variadic),
            })
            .collect(),
        IsSubjectKind::Operator(operator) => vec![operator.text.clone()],
    }
}

fn primary_subject_key(subject: &IsSubject) -> String {
    match &subject.kind {
        IsSubjectKind::Forms(forms) => forms
            .iter()
            .find_map(|form| match form {
                IsSubjectForm::Form(form) => Some(
                    primary_form_name(form).unwrap_or_else(|| key_for_form_or_declaration(form)),
                ),
                IsSubjectForm::PlaceholderForm(form) => Some(key_for_placeholder_form(form)),
                IsSubjectForm::Variadic(variadic) => Some(key_for_variadic_parameter(variadic)),
            })
            .unwrap_or_default(),
        IsSubjectKind::Operator(operator) => operator.text.clone(),
    }
}

fn single_placeholder_subject_key(subject: &IsSubject) -> Option<String> {
    match &subject.kind {
        IsSubjectKind::Forms(forms) if forms.len() == 1 => match &forms[0] {
            IsSubjectForm::PlaceholderForm(form) => Some(key_for_placeholder_form(form)),
            _ => None,
        },
        _ => None,
    }
}

fn is_single_function_declaration(subject: &IsSubject) -> bool {
    match &subject.kind {
        IsSubjectKind::Forms(forms) if forms.len() == 1 => matches!(
            &forms[0],
            IsSubjectForm::Form(FormOrDeclaration {
                kind: FormOrDeclarationKind::FunctionDeclaration { .. },
                ..
            })
        ),
        _ => false,
    }
}

fn single_function_declaration_parameters(subject: &IsSubject) -> Option<Vec<String>> {
    let IsSubjectKind::Forms(forms) = &subject.kind else {
        return None;
    };
    let [
        IsSubjectForm::Form(FormOrDeclaration {
            kind: FormOrDeclarationKind::FunctionDeclaration { form, .. },
            ..
        }),
    ] = forms.as_slice()
    else {
        return None;
    };
    Some(function_form_parameters(form))
}

fn key_for_spec_subject(subject: &SpecSubject) -> String {
    match &subject.kind {
        SpecSubjectKind::Form(form) => key_for_form_or_declaration(form),
        SpecSubjectKind::Operator(operator) => operator.text.clone(),
    }
}

fn key_for_type_expression(ty: &TypeExpression) -> Option<(String, String)> {
    match ty {
        TypeExpression::Builtin { chain, .. } => {
            let signature = format!("\\\\{}", format_chain(chain));
            Some((signature.clone(), signature))
        }
        TypeExpression::Command(command) => Some((
            key_for_command_expression(command),
            shape_for_command_expression(command).signature,
        )),
        TypeExpression::Parameter { name, .. } => Some((name.clone(), name.clone())),
        TypeExpression::RefinedCommand(_)
        | TypeExpression::Tuple(_)
        | TypeExpression::Set(_)
        | TypeExpression::Function(_) => None,
    }
}

fn key_for_type_expression_in_context(
    ty: &TypeExpression,
    context: &TypeContext,
) -> Option<(String, String)> {
    match ty {
        TypeExpression::Builtin { chain, .. } => {
            let signature = format!("\\\\{}", format_chain(chain));
            Some((signature.clone(), signature))
        }
        TypeExpression::Command(command) => {
            let active_command = active_command_expression(command, context);
            Some((
                key_for_command_expression(&active_command),
                shape_for_command_expression(&active_command).signature,
            ))
        }
        TypeExpression::Parameter { name, .. } => Some((name.clone(), name.clone())),
        TypeExpression::RefinedCommand(_)
        | TypeExpression::Tuple(_)
        | TypeExpression::Set(_)
        | TypeExpression::Function(_) => None,
    }
}

fn key_for_expression(expression: &Expression) -> String {
    match &expression.kind {
        ExpressionKind::Name(name) | ExpressionKind::InferredName(name) => unstropped_name(name),
        ExpressionKind::VariadicSlice(slice) => key_for_variadic_slice(slice),
        ExpressionKind::VariadicAssignment { target, value } => format!(
            "{} := {}",
            key_for_variadic_slice(target),
            key_for_expression(value)
        ),
        ExpressionKind::FunctionCall { name, arguments } => {
            format!(
                "{}({})",
                name,
                arguments
                    .iter()
                    .map(key_for_expression)
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
        ExpressionKind::FunctionNamedCall { name, elements } => {
            format!(
                "{}[|{}|]",
                name,
                elements
                    .iter()
                    .map(|element| format!(
                        "{}:={}",
                        key_for_named_expression_lhs(&element.lhs),
                        key_for_expression(&element.expression)
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
        ExpressionKind::MemberCall {
            owner,
            name,
            arguments,
        } => format!(
            "{}{}{}({})",
            key_for_expression(owner),
            if matches!(owner.kind, ExpressionKind::Command(_)) {
                ".."
            } else {
                "."
            },
            name,
            arguments
                .iter()
                .map(key_for_expression)
                .collect::<Vec<_>>()
                .join(",")
        ),
        ExpressionKind::MemberAccess { owner, name } => {
            format!(
                "{}{}{}",
                key_for_expression(owner),
                if matches!(owner.kind, ExpressionKind::Command(_)) {
                    ".."
                } else {
                    "."
                },
                name
            )
        }
        ExpressionKind::Tuple(elements) => format!(
            "({})",
            elements
                .iter()
                .map(|element| match element {
                    TupleExpressionElement::Expression(expression) =>
                        key_for_expression(expression),
                    TupleExpressionElement::Operator(operator) => operator.text.clone(),
                })
                .collect::<Vec<_>>()
                .join(",")
        ),
        ExpressionKind::Set(set) => key_for_set_expression(set),
        ExpressionKind::Grouped { expression, .. } => key_for_expression(expression),
        ExpressionKind::Labeled { expression, .. } => key_for_expression(expression),
        ExpressionKind::SubsetCall(subset) => key_for_subset_call(subset),
        ExpressionKind::IndexedCall(call) => format!(
            "{}[{}]",
            call.target,
            call.indices
                .iter()
                .map(key_for_expression)
                .collect::<Vec<_>>()
                .join(",")
        ),
        ExpressionKind::Command(command) => key_for_command_expression(command),
        ExpressionKind::BuiltinCommand(command) => key_for_builtin_command_expression(command),
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => format!(
            "{}{}{}",
            key_for_expression(left),
            key_for_infix_command(command),
            key_for_expression(right)
        ),
        ExpressionKind::InfixSpecStatement { left, spec, right } => format!(
            "{}{}{}",
            key_for_expression(left),
            key_for_infix_spec(spec),
            key_for_expression(right)
        ),
        ExpressionKind::Prefix {
            operator,
            expression,
        } => format!(
            "{}{}",
            key_for_unary_operator(operator),
            key_for_expression(expression)
        ),
        ExpressionKind::Postfix {
            expression,
            operator,
        } => format!("{}{}", key_for_expression(expression), operator.text),
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => format!(
            "{} {} {}",
            key_for_expression(left),
            key_for_binary_operator(operator),
            key_for_expression(right)
        ),
        ExpressionKind::SpecStatement(statement) => format!(
            "{}\"{}\"{}",
            key_for_expression(&statement.subject),
            statement.operator,
            statement.name
        ),
        ExpressionKind::SpecStatementExpr {
            subject,
            operator,
            target,
        } => format!(
            "{}\"{}\"{}",
            key_for_expression(subject),
            operator,
            key_for_expression(target)
        ),
        ExpressionKind::SpecLiteral(literal) => match &literal.form {
            SpecLiteralForm::Is(ty) => format!(
                "_ is {}",
                key_for_type_expression(ty)
                    .map(|(key, _)| key)
                    .unwrap_or_else(|| key_for_non_command_type_expression(ty))
            ),
            SpecLiteralForm::Spec { operator, target } => {
                format!("_\"{}\"{}", operator, key_for_expression(target))
            }
        },
        ExpressionKind::Satisfies { subject, spec } => format!(
            "{} satisfies {}",
            key_for_expression(subject),
            key_for_expression(spec)
        ),
        ExpressionKind::Mapping { lhs, rhs } => {
            format!("{} => {}", key_for_expression(lhs), key_for_expression(rhs))
        }
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => format!(
            "{} memberOf {}",
            key_for_expression(subject),
            key_for_expression(collection)
        ),
        ExpressionKind::FreshFor { symbol, target } => format!(
            "{} freshFor {}",
            key_for_expression(symbol),
            key_for_expression(target)
        ),
        ExpressionKind::SpecPredicate(statement) => format!(
            "{}\"{}\"?{}",
            key_for_expression(&statement.subject),
            statement.operator,
            statement.name
        ),
        ExpressionKind::IsPredicate { subject, command } => {
            format!(
                "{} is? {}",
                key_for_expression(subject),
                key_for_command_expression(command)
            )
        }
        ExpressionKind::IsNotPredicate { subject, command } => format!(
            "{} is_not? {}",
            key_for_expression(subject),
            key_for_command_expression(command)
        ),
        ExpressionKind::IsBuiltinPredicate { subject, ty } => format!(
            "{} is? {}",
            key_for_expression(subject),
            key_for_type_expression(ty)
                .map(|(key, _)| key)
                .unwrap_or_else(|| key_for_non_command_type_expression(ty))
        ),
        ExpressionKind::IsNotBuiltinPredicate { subject, ty } => format!(
            "{} is_not? {}",
            key_for_expression(subject),
            key_for_type_expression(ty)
                .map(|(key, _)| key)
                .unwrap_or_else(|| key_for_non_command_type_expression(ty))
        ),
        ExpressionKind::IsRefinedPredicate { subject, command } => format!(
            "{} is? {}",
            key_for_expression(subject),
            key_for_refined_command_expression(command)
        ),
        ExpressionKind::IsNotRefinedPredicate { subject, command } => format!(
            "{} is_not? {}",
            key_for_expression(subject),
            key_for_refined_command_expression(command)
        ),
        ExpressionKind::IsType { subject, ty } => format!(
            "{} is {}",
            key_for_expression(subject),
            key_for_type_expression(ty)
                .map(|(key, _)| key)
                .unwrap_or_else(|| key_for_non_command_type_expression(ty))
        ),
        ExpressionKind::Coercion { ty, value } => format_coercion_expression(ty, value),
    }
}

fn key_for_variadic_parameter(parameter: &VariadicParameter) -> String {
    if parameter.dimensions.is_some() {
        return format_two_dimensional_parameter_slice(parameter);
    }
    let Some(start) = parameter
        .explicit_start
        .or_else(|| parameter.index.as_ref().map(|_| parameter.start))
    else {
        return match &parameter.length {
            Some(length) => format!("{}...{length}", parameter.name),
            None => format!("{}...", parameter.name),
        };
    };
    match (&parameter.index, &parameter.length) {
        (Some(index), Some(end)) => format!("{}[{start}...{index}...{end}]", parameter.name),
        (Some(index), None) => format!("{}[{start}...{index}...]", parameter.name),
        (None, Some(end)) => format!("{}[{start}...{end}]", parameter.name),
        (None, None) => format!("{}[{start}...]", parameter.name),
    }
}

fn key_for_variadic_slice(slice: &VariadicSlice) -> String {
    if let Some(dimensions) = &slice.dimensions {
        return format!(
            "{}[{},{}]",
            slice.name,
            key_for_variadic_slice_axis(&dimensions.rows),
            key_for_variadic_slice_axis(&dimensions.columns)
        );
    }
    let Some(start) = slice.start.as_deref() else {
        return match &slice.end {
            Some(end) => format!("{}...{end}", slice.name),
            None => format!("{}...", slice.name),
        };
    };
    match (&slice.index, &slice.end) {
        (Some(index), Some(end)) => {
            format!("{}[{start}...{index}...{end}]", slice.name)
        }
        (Some(index), None) => format!("{}[{start}...{index}...]", slice.name),
        (None, Some(end)) => format!("{}[{start}...{end}]", slice.name),
        (None, None) => format!("{}[{start}...]", slice.name),
    }
}

fn key_for_variadic_slice_axis(axis: &VariadicSliceAxis) -> String {
    match axis {
        VariadicSliceAxis::All => "...".to_owned(),
        VariadicSliceAxis::Index(index) => index.clone(),
        VariadicSliceAxis::Range { start, index, end } => match index {
            Some(index) => format!("{start}...{index}...{end}"),
            None => format!("{start}...{end}"),
        },
    }
}

fn key_for_subset_call(subset: &SubsetCall) -> String {
    match subset {
        SubsetCall::One { target, first, .. } => format!("{target}[{first}]"),
        SubsetCall::Two {
            target,
            first,
            second,
            ..
        } => format!("{target}[{first},{second}]"),
        SubsetCall::Nested {
            target,
            outer,
            inner_target,
            ..
        } => format!("{target}[{outer}[{inner_target}]]"),
    }
}

fn format_coercion_expression(ty: &TypeExpression, value: &Expression) -> String {
    format!(
        "{}{}{}",
        key_for_type_expression(ty)
            .map(|(key, _)| key)
            .unwrap_or_else(|| key_for_non_command_type_expression(ty)),
        "@",
        key_for_expression(value)
    )
}

fn key_for_unary_operator(operator: &UnaryOperator) -> String {
    match operator {
        UnaryOperator::Arithmetic(operator) | UnaryOperator::Named(operator) => {
            operator.text.clone()
        }
    }
}

fn key_for_binary_operator(operator: &BinaryOperator) -> String {
    match operator {
        BinaryOperator::Equality(operator)
        | BinaryOperator::Special(operator)
        | BinaryOperator::Add(operator)
        | BinaryOperator::Subtract(operator)
        | BinaryOperator::Multiply(operator)
        | BinaryOperator::Divide(operator)
        | BinaryOperator::Power(operator) => {
            key_for_binary_operator_parts(&operator.text, operator.kind, false)
        }
        BinaryOperator::Named(operator) => {
            key_for_binary_operator_parts(&operator.name, operator.kind, true)
        }
    }
}

fn key_for_binary_operator_parts(symbol: &str, kind: NamedOperatorKind, named: bool) -> String {
    let body = if named {
        format!("|{symbol}|")
    } else {
        symbol.to_owned()
    };
    match kind {
        NamedOperatorKind::Plain => body,
        NamedOperatorKind::LeftColon => format!(":{body}"),
        NamedOperatorKind::RightColon => format!("{body}:"),
        NamedOperatorKind::BothColon => format!(":{body}:"),
    }
}

fn key_for_non_command_type_expression(ty: &TypeExpression) -> String {
    match ty {
        TypeExpression::Parameter { name, .. } => name.clone(),
        TypeExpression::Builtin { chain, .. } => format!("\\\\{}", format_chain(chain)),
        TypeExpression::Command(command) => key_for_command_expression(command),
        TypeExpression::RefinedCommand(command) => key_for_refined_command_expression(command),
        TypeExpression::Tuple(tuple) => format!(
            "({})",
            tuple
                .elements
                .iter()
                .map(key_for_function_type_spec)
                .collect::<Vec<_>>()
                .join(",")
        ),
        TypeExpression::Set(set) => format!(
            "{{{}:...}}",
            match &set.element {
                SetTypeElement::Spec(spec) => key_for_function_type_spec(spec),
                SetTypeElement::Tuple(tuple) => format!(
                    "({})",
                    tuple
                        .elements
                        .iter()
                        .map(key_for_function_type_spec)
                        .collect::<Vec<_>>()
                        .join(",")
                ),
            }
        ),
        TypeExpression::Function(function_type) => format_function_type(
            &function_type
                .inputs
                .iter()
                .filter_map(function_type_spec_as_fact)
                .collect::<Vec<_>>(),
            &function_type_spec_as_fact(&function_type.output).unwrap_or(
                FunctionTypeFactSpec::Spec {
                    operator: "?".to_owned(),
                    target: "?".to_owned(),
                },
            ),
        ),
    }
}

fn key_for_function_type_spec(spec: &FunctionTypeSpec) -> String {
    function_type_spec_as_fact(spec)
        .as_ref()
        .map(format_function_type_spec)
        .unwrap_or_else(|| "?".to_owned())
}

fn key_for_named_expression_lhs(lhs: &FunctionNamedExpressionElementLhs) -> String {
    format!("{lhs:?}")
}

fn key_for_form_or_declaration(form: &FormOrDeclaration) -> String {
    match &form.kind {
        FormOrDeclarationKind::Name(name) => name.clone(),
        FormOrDeclarationKind::MappingParameter { owner, selector } => {
            format!("{owner}.{}", selector.name())
        }
        FormOrDeclarationKind::FunctionDeclaration { name, form } => {
            let name = name.as_ref().unwrap_or(&form.name);
            let args = form
                .magnetic_placeholder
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
                .collect::<Vec<_>>()
                .join(",");
            if args.is_empty() {
                name.clone()
            } else {
                format!("{name}({args})")
            }
        }
        FormOrDeclarationKind::TupleDeclaration { name, form } => {
            let tuple = format!(
                "({})",
                form.elements
                    .iter()
                    .map(|element| match element {
                        TupleFormElement::Form(form) => key_for_form_or_declaration(form),
                        TupleFormElement::Operator(operator) => operator.text.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join(",")
            );
            name.as_ref()
                .map(|name| format!("{name}:={tuple}"))
                .unwrap_or(tuple)
        }
        FormOrDeclarationKind::SetDeclaration { name, form } => {
            let set = format!("{{{}}}", key_for_set_target(&form.target));
            name.as_ref()
                .map(|name| format!("{name}:={set}"))
                .unwrap_or(set)
        }
        FormOrDeclarationKind::InfixOperator {
            left,
            operator,
            right,
        } => format!("{}{}{}", left.name, operator.text, right.name),
        FormOrDeclarationKind::PrefixOperator {
            operator,
            placeholder,
        } => format!("{}{}", operator.text, placeholder.name),
        FormOrDeclarationKind::PostfixOperator {
            placeholder,
            operator,
        } => format!("{}{}", placeholder.name, operator.text),
    }
}

fn disambiguation_key_and_parameters(
    form: &FormOrDeclaration,
) -> Option<(DisambiguationKey, Vec<String>)> {
    match &form.kind {
        FormOrDeclarationKind::FunctionDeclaration { name: None, form } => {
            let parameters = function_form_parameters(form);
            Some((
                DisambiguationKey::Function {
                    name: form.name.clone(),
                    arity: parameters.len(),
                },
                parameters,
            ))
        }
        FormOrDeclarationKind::InfixOperator {
            left,
            operator,
            right,
        } => Some((
            DisambiguationKey::BinaryOperator(operator.text.clone()),
            vec![left.name.clone(), right.name.clone()],
        )),
        FormOrDeclarationKind::PrefixOperator {
            operator,
            placeholder,
        } => Some((
            DisambiguationKey::PrefixOperator(operator.text.clone()),
            vec![placeholder.name.clone()],
        )),
        FormOrDeclarationKind::PostfixOperator {
            placeholder,
            operator,
        } => Some((
            DisambiguationKey::PostfixOperator(operator.text.clone()),
            vec![placeholder.name.clone()],
        )),
        FormOrDeclarationKind::Name(_)
        | FormOrDeclarationKind::MappingParameter { .. }
        | FormOrDeclarationKind::FunctionDeclaration { name: Some(_), .. }
        | FormOrDeclarationKind::TupleDeclaration { .. }
        | FormOrDeclarationKind::SetDeclaration { .. } => None,
    }
}

fn provided_symbol_key_and_parameters(
    lhs: &ExpressionAliasLhs,
) -> Option<(DisambiguationKey, Vec<String>)> {
    match lhs {
        ExpressionAliasLhs::Form(FormOrDeclaration {
            kind: FormOrDeclarationKind::Name(name),
            ..
        }) => Some((
            DisambiguationKey::Function {
                name: name.clone(),
                arity: 0,
            },
            Vec::new(),
        )),
        ExpressionAliasLhs::Form(form) => disambiguation_key_and_parameters(form)
            .map(|(key, parameters)| (normalize_placeholder_operator_key(key), parameters)),
        ExpressionAliasLhs::Command(CommandHeaderNode {
            chain, paren_args, ..
        }) => {
            let name = format!("\\{}", format_chain(chain));
            let parameters = paren_args
                .first()
                .map(|args| {
                    args.forms
                        .iter()
                        .map(key_for_form_or_declaration)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            Some((
                DisambiguationKey::Function {
                    name,
                    arity: parameters.len(),
                },
                parameters,
            ))
        }
        ExpressionAliasLhs::InfixCommand(_) => None,
        // A member capability `x.f(a_)` is keyed by the member name and its
        // argument arity; the owner (`x`, the subject) is bound separately as the
        // rule's `owner_subject`, so it is not a parameter here.
        ExpressionAliasLhs::Member(member) => {
            let parameters = member
                .arguments
                .iter()
                .map(|argument| argument.name.clone())
                .collect::<Vec<_>>();
            Some((
                DisambiguationKey::Function {
                    name: member.member.clone(),
                    arity: parameters.len(),
                },
                parameters,
            ))
        }
    }
}

fn normalize_placeholder_operator_key(key: DisambiguationKey) -> DisambiguationKey {
    match key {
        DisambiguationKey::BinaryOperator(operator)
            if operator.starts_with('[') && operator.ends_with(']') =>
        {
            DisambiguationKey::BinaryOperator(operator[1..operator.len() - 1].to_owned())
        }
        key => key,
    }
}

fn function_form_parameters(form: &FunctionForm) -> Vec<String> {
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

fn key_for_placeholder_form(form: &PlaceholderForm) -> String {
    match &form.kind {
        PlaceholderFormKind::Placeholder(placeholder) => placeholder.name.clone(),
        PlaceholderFormKind::Variadic(parameter) => parameter.name.clone(),
        PlaceholderFormKind::Function {
            placeholder,
            arguments,
        } => format!(
            "{}({})",
            placeholder.name,
            arguments
                .iter()
                .map(|argument| argument.name.clone())
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn key_for_set_target(target: &SetTarget) -> String {
    match &target.kind {
        SetTargetKind::Name(name) => name.clone(),
        SetTargetKind::PlaceholderForm(form) => key_for_placeholder_form(form),
        SetTargetKind::Expression { expression, .. } => key_for_expression(expression),
        SetTargetKind::Alias { name, target } => {
            format!("{name}:={}", key_for_set_target(target))
        }
        SetTargetKind::Introduction { name, target } => {
            format!("{name}::={}", key_for_set_target(target))
        }
        SetTargetKind::Function { name, arguments } => format!(
            "{}({})",
            name,
            arguments
                .iter()
                .map(key_for_set_target)
                .collect::<Vec<_>>()
                .join(",")
        ),
        SetTargetKind::Tuple(elements) => format!(
            "({})",
            elements
                .iter()
                .map(|element| match element {
                    SetTargetElement::Target(target) => key_for_set_target(target),
                    SetTargetElement::Operator(operator) => operator.text.clone(),
                })
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn key_for_set_expression(set: &SetExpression) -> String {
    let mut key = format!(
        "{{{}:{}}}",
        key_for_set_target(&set.target),
        set.specs
            .iter()
            .map(key_for_expression)
            .collect::<Vec<_>>()
            .join(",")
    );
    if let Some(predicate) = &set.predicate {
        key.push('|');
        key.push_str(&key_for_set_predicate(predicate));
    }
    key
}

fn key_for_set_predicate(predicate: &SetPredicate) -> String {
    match predicate {
        SetPredicate::Expression(expression) => key_for_expression(expression),
        SetPredicate::Definition { target, value, .. } => {
            format!(
                "{}:={}",
                key_for_set_target(target),
                key_for_expression(value)
            )
        }
    }
}

fn key_for_command_expression(command: &CommandExpression) -> String {
    let mut key = format!("\\{}", format_chain(&command.chain));
    append_expression_args(&mut key, &command.head_args);
    for tail in &command.tail {
        key.push(':');
        key.push_str(&format_chain(&tail.chain));
        append_expression_args(&mut key, &tail.args);
    }
    for args in &command.paren_args {
        key.push('(');
        key.push_str(
            &args
                .expressions
                .iter()
                .map(key_for_expression)
                .collect::<Vec<_>>()
                .join(","),
        );
        key.push(')');
    }
    if let Some(context) = &command.context {
        key.push_str(&key_for_command_context(context));
    }
    key
}

fn key_for_command_context(context: &CommandContext) -> String {
    let label = match context.kind {
        CommandContextKind::Using => "#using",
        CommandContextKind::Given => "#given",
    };
    format!(
        "{label}{{{}}}",
        context
            .arguments
            .iter()
            .map(key_for_command_context_argument)
            .collect::<Vec<_>>()
            .join(";")
    )
}

fn key_for_command_context_argument(argument: &CommandContextArgument) -> String {
    match argument {
        CommandContextArgument::Assignment { name, value, .. } => {
            format!("{name}:={}", key_for_expression(value))
        }
        CommandContextArgument::Declaration(statement) => key_for_declaration_statement(statement),
        CommandContextArgument::Expression(expression) => key_for_expression(expression),
        CommandContextArgument::Text(text) => text.clone(),
    }
}

fn key_for_builtin_command_expression(command: &BuiltinCommandExpression) -> String {
    if let Some(name) = extract_symbol_for_name(command) {
        return format!("\\\\symbol:for{{{name}}}");
    }
    if let Some(arg) = extract_value_for_arg(command) {
        return match arg {
            ValueForArg::Name(name) => format!("\\\\value:for{{{name}}}"),
            ValueForArg::SymbolFor(name) => format!("\\\\value:for{{\\\\symbol:for{{{name}}}}}"),
        };
    }
    if let Some(arg) = extract_symbolic_form_arg(command) {
        return match arg {
            SymbolicFormArg::Expression(expression) => {
                format!("\\\\symbolicForm:of{{{}}}", key_for_expression(&expression))
            }
            SymbolicFormArg::Label(label) => {
                format!("\\\\symbolicForm:of{{(:{label}:)}}")
            }
        };
    }
    let mut key = format!("\\\\{}", format_chain(&command.chain));
    append_builtin_args(&mut key, &command.head_args);
    for tail in &command.tail {
        key.push(':');
        key.push_str(&format_chain(&tail.chain));
        append_builtin_args(&mut key, &tail.args);
    }
    key
}

fn key_for_refined_command_expression(command: &RefinedCommandExpression) -> String {
    let mut key = "\\".to_string();
    if let Some(prefix) = &command.prefix_chain {
        key.push_str(&format_chain(prefix));
        key.push_str("::");
    }
    for (index, part) in command.parts.iter().enumerate() {
        if index > 0 {
            key.push_str("::");
        }
        key.push_str(&format_chain(&part.chain));
        for tail in &part.tail {
            key.push(':');
            key.push_str(&format_chain(&tail.chain));
            append_expression_args(&mut key, &tail.args);
        }
    }
    key.push_str("::");
    key.push_str(&format_refined_tail(&command.refined_tail));
    append_expression_args(&mut key, &command.head_args);
    for tail in &command.tail {
        key.push(':');
        key.push_str(&format_chain(&tail.chain));
        append_expression_args(&mut key, &tail.args);
    }
    for args in &command.paren_args {
        key.push('(');
        key.push_str(
            &args
                .expressions
                .iter()
                .map(key_for_expression)
                .collect::<Vec<_>>()
                .join(","),
        );
        key.push(')');
    }
    key
}

fn key_for_refined_command_base(command: &RefinedCommandExpression) -> String {
    let mut key = format!("\\{}", format_refined_tail(&command.refined_tail));
    append_expression_args(&mut key, &command.head_args);
    for tail in &command.tail {
        key.push(':');
        key.push_str(&format_chain(&tail.chain));
        append_expression_args(&mut key, &tail.args);
    }
    for args in &command.paren_args {
        key.push('(');
        key.push_str(
            &args
                .expressions
                .iter()
                .map(key_for_expression)
                .collect::<Vec<_>>()
                .join(","),
        );
        key.push(')');
    }
    key
}

fn key_for_refined_command_part(
    command: &RefinedCommandExpression,
    part: &RefinedExpressionPart,
) -> String {
    let mut key = "\\".to_string();
    if let Some(prefix) = &command.prefix_chain {
        key.push_str(&format_chain(prefix));
        key.push_str("::");
    }
    key.push_str(&format_chain(&part.chain));
    for tail in &part.tail {
        key.push(':');
        key.push_str(&format_chain(&tail.chain));
        append_expression_args(&mut key, &tail.args);
    }
    key.push_str("::");
    let base = key_for_refined_command_base(command);
    key.push_str(base.strip_prefix('\\').unwrap_or(&base));
    key
}

fn key_for_refined_command_with_tail(
    command: &RefinedCommandExpression,
    tail_text: &str,
) -> String {
    let mut key = "\\".to_string();
    if let Some(prefix) = &command.prefix_chain {
        key.push_str(&format_chain(prefix));
        key.push_str("::");
    }
    for (index, part) in command.parts.iter().enumerate() {
        if index > 0 {
            key.push_str("::");
        }
        key.push_str(&format_chain(&part.chain));
        for tail in &part.tail {
            key.push(':');
            key.push_str(&format_chain(&tail.chain));
            append_expression_args(&mut key, &tail.args);
        }
    }
    key.push_str("::");
    key.push_str(tail_text);
    key
}

fn refined_command_signature_with_tail(
    command: &RefinedCommandExpression,
    tail_text: &str,
) -> String {
    let mut signature = "\\".to_string();
    if let Some(prefix) = &command.prefix_chain {
        signature.push_str(&format_chain(prefix));
        signature.push_str("::");
    }
    let mut arg_groups = Vec::new();
    for (index, part) in command.parts.iter().enumerate() {
        if index > 0 {
            signature.push_str("::");
        }
        signature.push_str(&format_chain(&part.chain));
        add_expression_tail(&mut signature, &mut arg_groups, &part.tail);
    }
    signature.push_str("::");
    signature.push_str(tail_text);
    signature
}

fn key_for_infix_command(command: &InfixCommand) -> String {
    let mut key = format!("\\.{}", format_chain(&command.chain));
    append_expression_args(&mut key, &command.head_args);
    for tail in &command.tail {
        key.push(':');
        key.push_str(&format_chain(&tail.chain));
        append_expression_args(&mut key, &tail.args);
    }
    key.push_str("./");
    key
}

fn key_for_infix_spec(spec: &InfixSpec) -> String {
    if let Some(refinement) = &spec.refinement {
        let command = RefinedCommandExpression {
            span: spec.span,
            prefix_chain: refinement.prefix_chain.clone(),
            parts: refinement.parts.clone(),
            refined_tail: RefinedTail::Chain(spec.chain.clone()),
            head_args: spec.head_args.clone(),
            tail: spec.tail.clone(),
            paren_args: Vec::new(),
        };
        let refined_key = key_for_refined_command_expression(&command);
        return format!(
            "\\:{}{}",
            refined_key.strip_prefix('\\').unwrap_or(&refined_key),
            if spec.predicate { "?:/" } else { ":/" }
        );
    }

    let mut key = format!("\\:{}", format_chain(&spec.chain));
    append_expression_args(&mut key, &spec.head_args);
    for tail in &spec.tail {
        key.push(':');
        key.push_str(&format_chain(&tail.chain));
        append_expression_args(&mut key, &tail.args);
    }
    if spec.predicate {
        key.push_str("?:/");
    } else {
        key.push_str(":/");
    }
    key
}

fn append_expression_args(key: &mut String, groups: &[CurlyExpressionArgs]) {
    for args in groups {
        key.push('{');
        let values = args
            .expressions
            .iter()
            .map(key_for_expression)
            .collect::<Vec<_>>();
        if let Some(rows) = &args.rows {
            let mut offset = 0usize;
            let mut rendered_rows = Vec::new();
            for count in rows {
                let end = (offset + count).min(values.len());
                rendered_rows.push(values[offset..end].join(","));
                offset = end;
            }
            key.push_str(&rendered_rows.join(";"));
        } else {
            key.push_str(&values.join(","));
        }
        key.push('}');
    }
}

fn append_builtin_args(key: &mut String, groups: &[BuiltinCommandArgs]) {
    for args in groups {
        key.push('{');
        key.push_str(
            &args
                .arguments
                .iter()
                .map(key_for_builtin_command_argument)
                .collect::<Vec<_>>()
                .join(";"),
        );
        key.push('}');
    }
}

fn key_for_builtin_command_argument(argument: &BuiltinCommandArgument) -> String {
    match argument {
        BuiltinCommandArgument::Text(text) => text.clone(),
        BuiltinCommandArgument::Expression(expression) => key_for_expression(expression),
        BuiltinCommandArgument::Declaration(statement) => key_for_declaration_statement(statement),
        BuiltinCommandArgument::LabelRef(label) => format!("(:{label}:)"),
    }
}

fn key_for_declaration_statement(statement: &DeclarationStatement) -> String {
    let mut key = declaration_subject_keys(statement).join(", ");
    if let Some(expansion) = &statement.expansion {
        key.push_str(" ::= ");
        key.push_str(&primary_subject_key(expansion));
    }
    if let Some(definition) = &statement.definition {
        key.push_str(" := ");
        key.push_str(&key_for_expression(definition));
    }
    if let Some(relation) = &statement.relation {
        match relation {
            DeclarationRelation::Is(ty) => {
                key.push_str(" is ");
                key.push_str(
                    &key_for_type_expression(ty)
                        .map(|(key, _)| key)
                        .unwrap_or_else(|| key_for_non_command_type_expression(ty)),
                );
            }
            DeclarationRelation::Spec { operator, target } => {
                key.push_str(&format!(" \"{operator}\" {}", key_for_expression(target)));
            }
            DeclarationRelation::InfixSpec { spec, target } => {
                key.push_str(&key_for_infix_spec(spec));
                key.push_str(&key_for_expression(target));
            }
        }
    }
    key
}

fn command_expression_arguments(command: &CommandExpression) -> Vec<&Expression> {
    command
        .head_args
        .iter()
        .flat_map(|args| args.expressions.iter())
        .chain(
            command
                .tail
                .iter()
                .flat_map(|tail| tail.args.iter())
                .flat_map(|args| args.expressions.iter()),
        )
        .chain(
            command
                .paren_args
                .iter()
                .flat_map(|args| args.expressions.iter()),
        )
        .collect()
}

fn infix_command_arguments(command: &InfixCommand) -> Vec<&Expression> {
    command
        .head_args
        .iter()
        .flat_map(|args| args.expressions.iter())
        .chain(
            command
                .tail
                .iter()
                .flat_map(|tail| tail.args.iter())
                .flat_map(|args| args.expressions.iter()),
        )
        .collect()
}

fn infix_spec_arguments(spec: &InfixSpec) -> Vec<&Expression> {
    spec.refinement
        .iter()
        .flat_map(|refinement| refinement.parts.iter())
        .flat_map(|part| part.tail.iter())
        .flat_map(|tail| tail.args.iter())
        .flat_map(|args| args.expressions.iter())
        .chain(
            spec.head_args
                .iter()
                .flat_map(|args| args.expressions.iter()),
        )
        .chain(
            spec.tail
                .iter()
                .flat_map(|tail| tail.args.iter())
                .flat_map(|args| args.expressions.iter()),
        )
        .collect()
}

fn refined_command_expression_arguments(command: &RefinedCommandExpression) -> Vec<&Expression> {
    command
        .parts
        .iter()
        .flat_map(|part| part.tail.iter())
        .flat_map(|tail| tail.args.iter())
        .flat_map(|args| args.expressions.iter())
        .chain(refined_command_base_arguments(command))
        .collect()
}

fn refined_command_part_own_arguments(part: &RefinedExpressionPart) -> Vec<&Expression> {
    part.tail
        .iter()
        .flat_map(|tail| tail.args.iter())
        .flat_map(|args| args.expressions.iter())
        .collect()
}

fn refined_command_base_arguments(command: &RefinedCommandExpression) -> Vec<&Expression> {
    command
        .head_args
        .iter()
        .flat_map(|args| args.expressions.iter())
        .chain(
            command
                .tail
                .iter()
                .flat_map(|tail| tail.args.iter())
                .flat_map(|args| args.expressions.iter()),
        )
        .chain(
            command
                .paren_args
                .iter()
                .flat_map(|args| args.expressions.iter()),
        )
        .collect()
}

fn actuals_for_type_key(signature: &str, ty: &str) -> Option<Vec<String>> {
    if signature.starts_with("\\.") || signature.contains("::") {
        return None;
    }
    let ty = strip_command_context_key_suffix(ty);

    let parts = signature.split(':').collect::<Vec<_>>();
    let first = parts.first()?;
    let mut rest = ty.strip_prefix(first)?;
    let mut actuals = Vec::new();
    collect_adjacent_key_args(&mut rest, &mut actuals)?;

    for part in parts.iter().skip(1) {
        rest = rest.strip_prefix(':')?;
        rest = rest.strip_prefix(part)?;
        collect_adjacent_key_args(&mut rest, &mut actuals)?;
    }

    rest.is_empty().then_some(actuals)
}

fn actuals_for_refined_type_key(signature: &str, ty: &str) -> Option<Vec<String>> {
    let signature_segments = split_refined_key(signature)?;
    let ty_segments = split_refined_key(ty)?;
    if signature_segments.len() != ty_segments.len() {
        return None;
    }

    let mut actuals = Vec::new();
    for (signature_segment, ty_segment) in signature_segments.iter().zip(&ty_segments) {
        collect_segment_actuals(signature_segment, ty_segment, &mut actuals)?;
    }
    Some(actuals)
}

fn collect_segment_actuals(
    signature_segment: &str,
    ty_segment: &str,
    actuals: &mut Vec<String>,
) -> Option<()> {
    let parts = signature_segment.split(':').collect::<Vec<_>>();
    let first = parts.first()?;
    let mut rest = ty_segment.strip_prefix(first)?;
    collect_adjacent_key_args(&mut rest, actuals)?;

    for part in parts.iter().skip(1) {
        rest = rest.strip_prefix(':')?;
        rest = rest.strip_prefix(part)?;
        collect_adjacent_key_args(&mut rest, actuals)?;
    }

    rest.is_empty().then_some(())
}

fn split_refined_key(key: &str) -> Option<Vec<String>> {
    let body = key.strip_prefix('\\')?;
    let mut segments = Vec::new();
    let mut start = 0;
    let mut index = 0;
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;

    while index < body.len() {
        let rest = &body[index..];
        if rest.starts_with("::") && paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 {
            segments.push(body[start..index].to_owned());
            index += "::".len();
            start = index;
            continue;
        }

        let ch = rest.chars().next()?;
        match ch {
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ => {}
        }
        index += ch.len_utf8();
    }

    segments.push(body[start..].to_owned());
    (segments.len() >= 2).then_some(segments)
}

fn collect_adjacent_key_args(rest: &mut &str, actuals: &mut Vec<String>) -> Option<()> {
    loop {
        let Some(open) = rest.chars().next() else {
            return Some(());
        };
        let close = match open {
            '{' => '}',
            '(' => ')',
            _ => return Some(()),
        };
        let end = find_balanced_group_end(rest, open, close)?;
        let inside = &rest[open.len_utf8()..end - close.len_utf8()];
        actuals.extend(split_key_arg_list(inside));
        *rest = &rest[end..];
    }
}

fn split_key_arg_list(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut start = 0;
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;

    for (index, ch) in input.char_indices() {
        match ch {
            ',' | ';' if paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 => {
                let arg = input[start..index].trim();
                if !arg.is_empty() {
                    args.push(arg.to_owned());
                }
                start = index + ch.len_utf8();
            }
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ => {}
        }
    }

    let tail = input[start..].trim();
    if !tail.is_empty() {
        args.push(tail.to_owned());
    }
    args
}

fn header_forms(header: &CommandHeader) -> Vec<&FormOrDeclaration> {
    match header {
        CommandHeader::Command(command) => command_header_forms(command),
        CommandHeader::Infix(command) => infix_header_forms(command),
        CommandHeader::InfixSpec(spec) => infix_spec_header_forms(spec),
        CommandHeader::Refined(command) => refined_header_forms(command),
    }
}

fn command_header_forms(command: &CommandHeaderNode) -> Vec<&FormOrDeclaration> {
    command
        .head_args
        .iter()
        .flat_map(|args| args.forms.iter())
        .chain(
            command
                .tail
                .iter()
                .flat_map(|tail| tail.args.iter())
                .flat_map(|args| args.forms.iter()),
        )
        .chain(command.paren_args.iter().flat_map(|args| args.forms.iter()))
        .collect()
}

fn infix_header_forms(command: &InfixCommandHeader) -> Vec<&FormOrDeclaration> {
    command
        .left
        .iter()
        .chain(command.head_args.iter().flat_map(|args| args.forms.iter()))
        .chain(
            command
                .tail
                .iter()
                .flat_map(|tail| tail.args.iter())
                .flat_map(|args| args.forms.iter()),
        )
        .chain(command.right.iter())
        .collect()
}

fn infix_spec_header_forms(spec: &InfixSpecHeader) -> Vec<&FormOrDeclaration> {
    std::iter::once(&spec.left)
        .chain(spec.head_args.iter().flat_map(|args| args.forms.iter()))
        .chain(
            spec.tail
                .iter()
                .flat_map(|tail| tail.args.iter())
                .flat_map(|args| args.forms.iter()),
        )
        .chain(std::iter::once(&spec.right))
        .collect()
}

fn refined_header_forms(command: &RefinedCommandHeader) -> Vec<&FormOrDeclaration> {
    command
        .head_args
        .iter()
        .flat_map(|args| args.forms.iter())
        .chain(
            command
                .tail
                .iter()
                .flat_map(|tail| tail.args.iter())
                .flat_map(|args| args.forms.iter()),
        )
        .chain(command.paren_args.iter().flat_map(|args| args.forms.iter()))
        .collect()
}

fn primary_form_name(form: &FormOrDeclaration) -> Option<String> {
    match &form.kind {
        FormOrDeclarationKind::Name(name) => Some(name.clone()),
        FormOrDeclarationKind::MappingParameter { selector, .. } => {
            Some(selector.name().to_owned())
        }
        FormOrDeclarationKind::FunctionDeclaration { name, form } => {
            Some(name.as_ref().unwrap_or(&form.name).clone())
        }
        FormOrDeclarationKind::TupleDeclaration { name, .. }
        | FormOrDeclarationKind::SetDeclaration { name, .. } => name.clone(),
        FormOrDeclarationKind::InfixOperator { .. }
        | FormOrDeclarationKind::PrefixOperator { .. }
        | FormOrDeclarationKind::PostfixOperator { .. } => None,
    }
}

fn described_target_subject_key(target: &DeclaresTarget) -> String {
    match target {
        DeclaresTarget::Form(form) => {
            primary_form_name(form).unwrap_or_else(|| key_for_form_or_declaration(form))
        }
        DeclaresTarget::Declaration(statement) => primary_subject_key(&statement.subject),
    }
}

fn placeholder_pattern_name(form: &PlaceholderForm) -> Option<String> {
    match &form.kind {
        PlaceholderFormKind::Placeholder(placeholder) => Some(placeholder.name.clone()),
        PlaceholderFormKind::Variadic(parameter) => Some(parameter.name.clone()),
        PlaceholderFormKind::Function { placeholder, .. } => Some(placeholder.name.clone()),
    }
}

fn format_fact(fact: &TypeFact) -> String {
    match fact {
        TypeFact::Is { subject, ty, .. } => format!("{subject} is {ty}"),
        TypeFact::Spec {
            subject,
            operator,
            target,
        } => format!("{subject} \"{operator}\" {target}"),
        TypeFact::InfixSpec {
            subject,
            signature,
            args,
            target,
        } => {
            let rendered_args = if args.is_empty() {
                String::new()
            } else {
                format!("{{{}}}", args.join(", "))
            };
            format!("{subject} {signature}{rendered_args} {target}")
        }
        TypeFact::RefinedIs { subject, ty, .. } => format!("{subject} is {ty}"),
        TypeFact::MemberOf {
            subject,
            collection,
        } => format!("{subject} memberOf {collection}"),
        TypeFact::FunctionType {
            subject,
            inputs,
            output,
            ..
        } => format!("{subject} is {}", format_function_type(inputs, output)),
    }
}

fn format_function_type(inputs: &[FunctionTypeFactSpec], output: &FunctionTypeFactSpec) -> String {
    format!(
        "({}) => ({})",
        inputs
            .iter()
            .map(format_function_type_spec)
            .collect::<Vec<_>>()
            .join(", "),
        format_function_type_spec(output)
    )
}

fn format_function_type_spec(spec: &FunctionTypeFactSpec) -> String {
    match spec {
        FunctionTypeFactSpec::Is { ty, .. } => format!("_ is {ty}"),
        FunctionTypeFactSpec::Spec { operator, target } => format!("_ \"{operator}\" {target}"),
    }
}

// =============================================================================

#[cfg(test)]
mod scoped_text_tests {
    use super::*;
    use crate::events::Event;

    fn messages(log: &EventLog) -> Vec<String> {
        log.events()
            .iter()
            .filter_map(Event::as_message)
            .map(|message| message.message.clone())
            .collect()
    }

    #[test]
    fn inherits_outer_symbols_and_keeps_introductions_in_their_scope() {
        let mut context = TypeContext::default();
        context.declare_defined_symbol("x");
        let registry = SignatureRegistry::default();
        let mut log = EventLog::new();

        check_scoped_text_value(
            "<<let>>{.m := x.} Then {.m = x.}.<</let>> Outside {.x = x.}.",
            7,
            &context,
            Path::new("proof.mlg"),
            &registry,
            &mut log,
        );

        assert!(!log.has_errors(), "{:?}", messages(&log));
    }

    #[test]
    fn rejects_a_symbol_after_its_prose_scope_closes() {
        let mut context = TypeContext::default();
        context.declare_defined_symbol("x");
        let registry = SignatureRegistry::default();
        let mut log = EventLog::new();

        check_scoped_text_value(
            "<<let>>{.m := x.}<</let>> Outside {.m = x.}.",
            0,
            &context,
            Path::new("proof.mlg"),
            &registry,
            &mut log,
        );

        assert!(
            messages(&log)
                .iter()
                .any(|message| message.contains("Unrecognized symbol `m`")),
            "{:?}",
            messages(&log)
        );
    }

    #[test]
    fn rejects_unbalanced_prose_scope_markers() {
        let registry = SignatureRegistry::default();
        let mut log = EventLog::new();

        check_scoped_text_value(
            "<<exists>>{.x := x.}<</other>>",
            0,
            &TypeContext::default(),
            Path::new("proof.mlg"),
            &registry,
            &mut log,
        );

        assert!(
            messages(&log)
                .iter()
                .any(|message| message.contains("Mismatched prose scope closing marker")),
            "{:?}",
            messages(&log)
        );
    }

    fn make_registry_with_items(items: &[(&str, DefinitionKind)]) -> SignatureRegistry {
        let mut registry = SignatureRegistry::default();
        for (sig, kind) in items {
            registry.definitions.insert(
                sig.to_string(),
                DefinitionEntry {
                    kind: *kind,
                    shape: SignatureShape {
                        signature: sig.to_string(),
                        arg_groups: Vec::new(),
                        fallback_shapes: Vec::new(),
                    },
                    path: PathBuf::from("test.mlg"),
                    position: None,
                    placeholder_pattern: None,
                },
            );
        }
        registry
    }

    #[test]
    fn accepts_valid_theorem_axiom_and_conjecture_references() {
        let registry = make_registry_with_items(&[
            (r"\membership.axiom", DefinitionKind::Axiom),
            (r"\pythagorean.thm", DefinitionKind::Theorem),
            (r"\riemann.hypothesis", DefinitionKind::Conjecture),
        ]);
        let mut log = EventLog::new();
        check_scoped_text_value(
            "By {: \\membership.axiom :}, and then {: \\pythagorean.thm :} or {: \\riemann.hypothesis :}.",
            0,
            &TypeContext::default(),
            Path::new("test.mlg"),
            &registry,
            &mut log,
        );
        assert!(!log.has_errors(), "{:?}", messages(&log));
    }

    #[test]
    fn rejects_non_theorem_like_command_in_theorem_reference() {
        let registry = make_registry_with_items(&[
            (r"\set", DefinitionKind::Declares),
            (r"\element", DefinitionKind::Defines),
        ]);
        let mut log = EventLog::new();
        check_scoped_text_value(
            "See {: \\set :}.",
            0,
            &TypeContext::default(),
            Path::new("test.mlg"),
            &registry,
            &mut log,
        );
        assert!(
            messages(&log).iter().any(|msg| msg.contains(
                "must reference an Axiom, Conjecture, or Theorem, but `\\set` is a Declares"
            )),
            "{:?}",
            messages(&log)
        );
    }

    #[test]
    fn rejects_undefined_command_in_theorem_reference() {
        let registry = SignatureRegistry::default();
        let mut log = EventLog::new();
        check_scoped_text_value(
            "See {: \\unknown.thm :}.",
            0,
            &TypeContext::default(),
            Path::new("test.mlg"),
            &registry,
            &mut log,
        );
        assert!(
            messages(&log)
                .iter()
                .any(|msg| msg.contains("Undefined command signature `\\unknown.thm`")),
            "{:?}",
            messages(&log)
        );
    }

    #[test]
    fn rejects_invalid_theorem_reference_syntax() {
        let registry = SignatureRegistry::default();

        let mut log = EventLog::new();
        check_scoped_text_value(
            "See {: :}.",
            0,
            &TypeContext::default(),
            Path::new("test.mlg"),
            &registry,
            &mut log,
        );
        assert!(
            messages(&log)
                .iter()
                .any(|msg| msg.contains("MathLingua theorem reference cannot be empty")),
            "{:?}",
            messages(&log)
        );

        let mut log = EventLog::new();
        check_scoped_text_value(
            "See {: 1 + 1 :}.",
            0,
            &TypeContext::default(),
            Path::new("test.mlg"),
            &registry,
            &mut log,
        );
        assert!(
            messages(&log)
                .iter()
                .any(|msg| msg.contains("Expected `\\name` in `{: ... :}`")),
            "{:?}",
            messages(&log)
        );

        let mut log = EventLog::new();
        check_scoped_text_value(
            "See {: thm :}.",
            0,
            &TypeContext::default(),
            Path::new("test.mlg"),
            &registry,
            &mut log,
        );
        assert!(
            messages(&log)
                .iter()
                .any(|msg| msg.contains("Expected `\\name` in `{: ... :}`")),
            "{:?}",
            messages(&log)
        );

        let mut log = EventLog::new();
        check_scoped_text_value(
            "See {: \\thm{x} :}.",
            0,
            &TypeContext::default(),
            Path::new("test.mlg"),
            &registry,
            &mut log,
        );
        assert!(
            messages(&log)
                .iter()
                .any(|msg| msg
                    .contains("`{: ... :}` must contain a bare `\\name` with no arguments")),
            "{:?}",
            messages(&log)
        );

        let mut log = EventLog::new();
        check_scoped_text_value(
            "See {: \\thm",
            0,
            &TypeContext::default(),
            Path::new("test.mlg"),
            &registry,
            &mut log,
        );
        assert!(
            messages(&log)
                .iter()
                .any(|msg| msg.contains("Unclosed MathLingua theorem reference")),
            "{:?}",
            messages(&log)
        );
    }

    #[test]
    fn rejects_theorem_like_items_in_math_fragments() {
        let registry = make_registry_with_items(&[
            (r"\my.thm", DefinitionKind::Theorem),
            (r"\my.axiom", DefinitionKind::Axiom),
        ]);

        let mut log = EventLog::new();
        check_scoped_text_value(
            "Consider {. \\my.thm .}.",
            0,
            &TypeContext::default(),
            Path::new("test.mlg"),
            &registry,
            &mut log,
        );
        assert!(
            messages(&log)
                .iter()
                .any(|msg| msg.contains("`\\my.thm` is a Theorem and cannot be used in `{. ... .}`; use `{: \\my.thm :}` instead")),
            "{:?}",
            messages(&log)
        );

        let mut log = EventLog::new();
        check_scoped_text_value(
            "Consider {{. \\my.axiom .}}.",
            0,
            &TypeContext::default(),
            Path::new("test.mlg"),
            &registry,
            &mut log,
        );
        assert!(
            messages(&log)
                .iter()
                .any(|msg| msg.contains("`\\my.axiom` is an Axiom and cannot be used in `{. ... .}`; use `{: \\my.axiom :}` instead")),
            "{:?}",
            messages(&log)
        );

        let mut log = EventLog::new();
        check_scoped_text_value(
            "Consider {. x is \\my.thm .}.",
            0,
            &TypeContext::default(),
            Path::new("test.mlg"),
            &registry,
            &mut log,
        );
        assert!(
            messages(&log)
                .iter()
                .any(|msg| msg.contains("`\\my.thm` is a Theorem and cannot be used in `{. ... .}`; use `{: \\my.thm :}` instead")),
            "{:?}",
            messages(&log)
        );
    }
}

#[cfg(test)]
mod normalization_tests {
    use super::*;

    #[test]
    fn substitute_key_uses_longest_token_aligned_match() {
        let substitutions = HashMap::from([
            ("a".to_string(), "short".to_string()),
            ("a.b".to_string(), "long".to_string()),
        ]);

        assert_eq!(
            substitute_key("a.b + a + data", &substitutions),
            "long + short + data"
        );
    }

    #[test]
    fn cached_substitutions_preserve_transitive_normalization() {
        let mut context = TypeContext::default();
        context.add_substitution("z".to_string(), "y".to_string());
        context.add_substitution("y".to_string(), "x".to_string());

        assert_eq!(context.normalize_key("f(z, y)"), "f(x, x)");
    }

    #[test]
    fn additive_component_refinements_accumulate_adjectives() {
        let associative = TypeFact::RefinedIs {
            subject: "*".to_owned(),
            ty: r"\associative::binary.operation:on{X}".to_owned(),
            signature: r"\associative::binary.operation:on".to_owned(),
            base_ty: r"\binary.operation:on{X}".to_owned(),
            base_signature: r"\binary.operation:on".to_owned(),
        };
        let commutative = TypeFact::RefinedIs {
            subject: "*".to_owned(),
            ty: r"\commutative::binary.operation:on{X}".to_owned(),
            signature: r"\commutative::binary.operation:on".to_owned(),
            base_ty: r"\binary.operation:on{X}".to_owned(),
            base_signature: r"\binary.operation:on".to_owned(),
        };

        let combined = TypeFact::RefinedIs {
            subject: "*".to_owned(),
            ty: r"\commutative::associative::binary.operation:on{X}".to_owned(),
            signature: r"\commutative::associative::binary.operation:on".to_owned(),
            base_ty: r"\binary.operation:on{X}".to_owned(),
            base_signature: r"\binary.operation:on".to_owned(),
        };
        assert_eq!(
            merge_additive_type_facts(&associative, &commutative),
            Some(combined.clone())
        );

        let mut context = TypeContext::default();
        context.add_fact(associative);
        context.add_fact(commutative);
        assert!(prove_fact(
            &combined,
            &context,
            &SignatureRegistry::default()
        ));
    }
}

#[cfg(test)]
mod desugar_tests {
    use super::*;
    use crate::frontend::formulation::parser::parse_expression;

    fn operand(name: &str) -> Expression {
        Expression::new(Span::new(0, 0), ExpressionKind::Name(name.to_owned()))
    }

    #[test]
    fn named_operator_desugars_to_application() {
        // A bare name becomes a function call: `x |op| y` == `op(x, y)`.
        let call = desugar_named_operator_application(
            "op",
            Span::new(0, 0),
            vec![operand("x"), operand("y")],
        );
        match call.kind {
            ExpressionKind::FunctionCall { name, arguments } => {
                assert_eq!(name, "op");
                assert_eq!(arguments.len(), 2);
            }
            other => panic!("expected function call, got {other:?}"),
        }

        // A dotted path becomes a member call that tracks down through the value's
        // fields: `x |M.*| y` == `M.*(x, y)`.
        let call = desugar_named_operator_application(
            "M.*",
            Span::new(0, 0),
            vec![operand("x"), operand("y")],
        );
        match call.kind {
            ExpressionKind::MemberCall {
                owner,
                name,
                arguments,
            } => {
                assert!(matches!(owner.kind, ExpressionKind::Name(ref n) if n == "M"));
                assert_eq!(name, "*");
                assert_eq!(arguments.len(), 2);
            }
            other => panic!("expected member call, got {other:?}"),
        }

        // A longer path nests member accesses: `x |a.b.c| y` == `a.b.c(x, y)`.
        let call = desugar_named_operator_application(
            "a.b.c",
            Span::new(0, 0),
            vec![operand("x"), operand("y")],
        );
        match call.kind {
            ExpressionKind::MemberCall { owner, name, .. } => {
                assert_eq!(name, "c");
                assert!(matches!(owner.kind, ExpressionKind::MemberAccess { .. }));
            }
            other => panic!("expected member call, got {other:?}"),
        }
    }

    #[test]
    fn named_prefix_and_postfix_desugar_to_calls() {
        let expr = parse_expression("f| x").expect("prefix parses");
        let ExpressionKind::Prefix {
            operator,
            expression,
        } = &expr.kind
        else {
            panic!("expected prefix, got {:?}", expr.kind);
        };
        let call = named_prefix_operator_desugaring(operator, expression).expect("named prefix");
        assert!(matches!(
            call.kind,
            ExpressionKind::FunctionCall { ref name, ref arguments }
                if name == "f" && arguments.len() == 1
        ));

        let expr = parse_expression("x |f").expect("postfix parses");
        let ExpressionKind::Postfix {
            expression,
            operator,
        } = &expr.kind
        else {
            panic!("expected postfix, got {:?}", expr.kind);
        };
        let call = postfix_operator_desugaring(expression, operator);
        assert!(matches!(
            call.kind,
            ExpressionKind::FunctionCall { ref name, ref arguments }
                if name == "f" && arguments.len() == 1
        ));
    }
}
