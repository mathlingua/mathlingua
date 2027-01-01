use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

use super::euf::{binary_operator_symbol, canonical_expression_key, unwrap_expr};
use super::justify::{substitute_prop_fact, substitute_type_fact, unify_prop_facts};
use super::*;

// =============================================================================
// Data Structures
// =============================================================================

/// Canonical identifier for a binary relation or binary operator in Tier 1.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum BinaryTargetKey {
    /// Standalone command / infix command / infix spec signature (e.g.
    /// `\.real.lt./`, `\.real.+./`, `\:subset:/`, `\divides`).
    Command(String),
    /// Quoted specification operator (e.g. `"in"`).
    QuotedSpec(String),
    /// Symbolic or named binary operator in local scope (e.g. `+`, `*`, `<=`).
    Operator(String),
    /// Local 2-argument function call (`f(_, _)`).
    Function(String),
}

/// Identifies what owns a registered Tier 1 property: either a global command
/// or a positional/named component of a `Declares:`/`Refines:` structure.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum PropertyOwnerKey {
    Global(BinaryTargetKey),
    StructureComponent {
        type_signature: String,
        component_index: Option<usize>,
        pattern_key: BinaryTargetKey,
    },
}

/// Identity element specification for a Tier 1 `identity:` property.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum IdentitySpec {
    /// Fixed expression key (e.g., `0`, `1`, `\empty.set`).
    ExprKey(String),
    /// Tuple component index of the enclosing `Declares:`/`Refines:` structure
    /// (e.g., component 2 for `e` in `M ::= (X, *, e)`), with fallback key.
    Component {
        index: usize,
        fallback_key: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RegisteredTier1Kind {
    Unary(UnaryPropertyKind),
    ConverseOf(BinaryTargetKey),
    StrictOf(BinaryTargetKey),
    Identity(IdentitySpec),
}

#[derive(Clone, Debug)]
pub(super) struct RegisteredTier1Property {
    pub(super) owner: PropertyOwnerKey,
    pub(super) kind: RegisteredTier1Kind,
    /// Theorem/axiom signatures cited in `by:`. While checking one of these
    /// theorems, this property is disabled to prevent self-bootstrapping.
    pub(super) justifying_theorems: Vec<String>,
}

/// Operator/command head for a Tier 2 Shape 1 functorial closure rule.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum ClosureOpHead {
    Binary(BinaryTargetKey),
    UnaryPrefix(String),
    UnaryPostfix(String),
    Command(String),
    Function(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ClosureArgPattern {
    Var(String),
    Constant(String),
}

/// Tier 2 Shape 1: Functorial bottom-up closure `op(v_1, ..., v_k) is? R`.
#[derive(Clone, Debug)]
pub(super) struct AutoClosureRule {
    pub(super) source_theorem: Option<String>,
    pub(super) head: ClosureOpHead,
    pub(super) arg_patterns: Vec<ClosureArgPattern>,
    pub(super) param_vars: HashSet<String>,
    pub(super) arg_requirements: Vec<TypeFact>,
    pub(super) result_fact: TypeFact,
}

/// Tier 2 Shape 2: Conditional refinement promotion (same subject `X`).
#[derive(Clone, Debug)]
pub(super) struct AutoPromotionRule {
    pub(super) source_theorem: Option<String>,
    pub(super) subject_var: String,
    pub(super) param_vars: HashSet<String>,
    pub(super) premises: Vec<TypeFact>,
    pub(super) conclusion: TypeFact,
}

/// Tier 2 Shape 3: Derived characterization bridge (`X is? R iff P(X)`).
#[derive(Clone, Debug)]
pub(super) struct AutoBridgeRule {
    pub(super) source_theorem: Option<String>,
    pub(super) subject_var: String,
    pub(super) param_vars: HashSet<String>,
    pub(super) base_premises: Vec<TypeFact>,
    pub(super) refinement: TypeFact,
    pub(super) predicate: PropFact,
}

/// Automatic bidirectional bridge extracted directly from an atomic `Refines:` item.
#[derive(Clone, Debug)]
pub(super) struct RefinesBridgeRule {
    pub(super) refines_signature: String,
    pub(super) subject_var: String,
    pub(super) param_vars: HashSet<String>,
    pub(super) base_fact: TypeFact,
    pub(super) refined_fact: TypeFact,
    /// Atomic defining propositions from `satisfies:` / `specifies:`.
    pub(super) defining_props: Vec<PropFact>,
    /// True only when EVERY clause in `satisfies:` is atomic (allowing sound
    /// reverse folding `Facts => Refinement`).
    pub(super) can_fold: bool,
}

/// Collection-wide Stage 5 registry stored on `SignatureRegistry`.
#[derive(Clone, Debug, Default)]
pub(super) struct Stage5Registry {
    pub(super) tier1_properties: Vec<RegisteredTier1Property>,
    pub(super) auto_closures: Vec<AutoClosureRule>,
    pub(super) auto_promotions: Vec<AutoPromotionRule>,
    pub(super) auto_bridges: Vec<AutoBridgeRule>,
    pub(super) refines_bridges: Vec<RefinesBridgeRule>,
    /// True if any Tier 1 property is algebraic (`commutative`, `associative`,
    /// `idempotent`, or `identity`).
    pub(super) has_algebraic_tier1: bool,
    /// True if any Tier 1 property is relational (`reflexive`, `irreflexive`,
    /// `symmetric`, `asymmetric`, `antisymmetric`, `transitive`, `total`,
    /// `converseOf`, or `strictOf`).
    pub(super) has_relation_tier1: bool,
    /// True if any Tier 1 property is owned by a `StructureComponent`.
    pub(super) has_structure_tier1: bool,
    /// Global Tier 1 property indices keyed by `BinaryTargetKey`.
    pub(super) global_tier1_by_target: HashMap<BinaryTargetKey, Vec<usize>>,
    /// Structure-component Tier 1 property indices keyed by `type_signature`.
    pub(super) struct_tier1_by_type: HashMap<String, Vec<usize>>,
    /// Tier 1 `StrictOf(ns)` property indices keyed by non-strict target `ns`.
    pub(super) strict_partner_by_non_strict: HashMap<BinaryTargetKey, Vec<usize>>,
    /// Tier 1 `ConverseOf(target)` property indices keyed by either endpoint.
    pub(super) converse_partners_by_target: HashMap<BinaryTargetKey, Vec<usize>>,
    /// Shape 1 `AutoClosureRule` indices keyed by operator head.
    pub(super) auto_closures_by_head: HashMap<ClosureOpHead, Vec<usize>>,
}

impl Stage5Registry {
    pub(super) fn is_empty(&self) -> bool {
        self.tier1_properties.is_empty()
            && self.auto_closures.is_empty()
            && self.auto_promotions.is_empty()
            && self.auto_bridges.is_empty()
            && self.refines_bridges.is_empty()
    }

    pub(super) fn build_indexes(&mut self) {
        self.has_algebraic_tier1 = false;
        self.has_relation_tier1 = false;
        self.has_structure_tier1 = false;
        self.global_tier1_by_target.clear();
        self.struct_tier1_by_type.clear();
        self.strict_partner_by_non_strict.clear();
        self.converse_partners_by_target.clear();
        self.auto_closures_by_head.clear();

        for (idx, reg) in self.tier1_properties.iter().enumerate() {
            match &reg.kind {
                RegisteredTier1Kind::Unary(
                    UnaryPropertyKind::Commutative
                    | UnaryPropertyKind::Associative
                    | UnaryPropertyKind::Idempotent,
                )
                | RegisteredTier1Kind::Identity(_) => {
                    self.has_algebraic_tier1 = true;
                }
                RegisteredTier1Kind::Unary(
                    UnaryPropertyKind::Reflexive
                    | UnaryPropertyKind::Irreflexive
                    | UnaryPropertyKind::Symmetric
                    | UnaryPropertyKind::Asymmetric
                    | UnaryPropertyKind::Antisymmetric
                    | UnaryPropertyKind::Transitive
                    | UnaryPropertyKind::Total,
                ) => {
                    self.has_relation_tier1 = true;
                }
                RegisteredTier1Kind::StrictOf(ns) => {
                    self.has_relation_tier1 = true;
                    self.strict_partner_by_non_strict
                        .entry(ns.clone())
                        .or_default()
                        .push(idx);
                }
                RegisteredTier1Kind::ConverseOf(target) => {
                    self.has_relation_tier1 = true;
                    let owner_key = match &reg.owner {
                        PropertyOwnerKey::Global(k) => k,
                        PropertyOwnerKey::StructureComponent { pattern_key, .. } => pattern_key,
                    };
                    self.converse_partners_by_target
                        .entry(target.clone())
                        .or_default()
                        .push(idx);
                    if owner_key != target {
                        self.converse_partners_by_target
                            .entry(owner_key.clone())
                            .or_default()
                            .push(idx);
                    }
                }
            }

            match &reg.owner {
                PropertyOwnerKey::Global(k) => {
                    self.global_tier1_by_target
                        .entry(k.clone())
                        .or_default()
                        .push(idx);
                }
                PropertyOwnerKey::StructureComponent { type_signature, .. } => {
                    self.has_structure_tier1 = true;
                    self.struct_tier1_by_type
                        .entry(type_signature.clone())
                        .or_default()
                        .push(idx);
                }
            }
        }

        for (idx, rule) in self.auto_closures.iter().enumerate() {
            self.auto_closures_by_head
                .entry(rule.head.clone())
                .or_default()
                .push(idx);
        }
    }
}

/// Resolved active Tier 1 properties for a single binary operator or relation
/// in a given `TypeContext`.
#[derive(Clone, Debug, Default)]
pub(super) struct ActiveBinaryProps {
    pub(super) reflexive: bool,
    pub(super) irreflexive: bool,
    pub(super) symmetric: bool,
    pub(super) asymmetric: bool,
    pub(super) antisymmetric: bool,
    pub(super) transitive: bool,
    pub(super) total: bool,
    pub(super) converse_of: Option<BinaryTargetKey>,
    pub(super) strict_of: Option<BinaryTargetKey>,
    pub(super) commutative: bool,
    pub(super) associative: bool,
    pub(super) idempotent: bool,
    pub(super) identity_key: Option<String>,
}

impl ActiveBinaryProps {
    fn has_algebraic_props(&self) -> bool {
        self.commutative
            || self.associative
            || self.idempotent
            || self.identity_key.is_some()
    }
}

// =============================================================================
// Pass 1.5: Collection & Static Verification of Stage 5 Properties
// =============================================================================

pub(super) fn collect_and_validate_properties(
    files: &[ParsedSourceFile],
    registry: &mut SignatureRegistry,
    event_log: &mut EventLog,
) {
    // 1. Automatically extract direct `Refines:` bidirectional bridges.
    for file in files {
        for item in &file.document.items {
            if let TopLevelItem::Refines(group) = item {
                if let Some(bridge) = extract_refines_bridge(group, registry) {
                    registry.stage5.refines_bridges.push(bridge);
                }
            }
        }
    }

    // 2. Collect and validate `Appendix: . properties:` across all top-level items.
    for file in files {
        let mut locator = SourceLocator::new(&file.source);
        for (index, item) in file.document.items.iter().enumerate() {
            locator.begin_item();
            let fallback_row = file
                .item_ids
                .get(index)
                .map(|id| id.group_row)
                .unwrap_or_default();
            let position = Some(SourcePosition {
                row: fallback_row,
                column: 0,
            });
            match item {
                TopLevelItem::Declares(group) => {
                    if let Some(props) = &group.properties {
                        validate_and_register_tier1_item(
                            item,
                            &group.heading,
                            props,
                            &file.path,
                            position,
                            registry,
                            event_log,
                        );
                    }
                }
                TopLevelItem::Defines(group) => {
                    if let Some(props) = &group.properties {
                        validate_and_register_tier1_item(
                            item,
                            &group.heading,
                            props,
                            &file.path,
                            position,
                            registry,
                            event_log,
                        );
                    }
                }
                TopLevelItem::Realizes(group) => {
                    if let Some(props) = &group.properties {
                        validate_and_register_tier1_item(
                            item,
                            &group.heading,
                            props,
                            &file.path,
                            position,
                            registry,
                            event_log,
                        );
                    }
                }
                TopLevelItem::Refines(group) => {
                    if let Some(props) = &group.properties {
                        validate_and_register_tier1_item(
                            item,
                            &group.heading,
                            props,
                            &file.path,
                            position,
                            registry,
                            event_log,
                        );
                    }
                }
                TopLevelItem::States(group) => {
                    if let Some(props) = &group.properties {
                        validate_and_register_tier1_item(
                            item,
                            &group.heading,
                            props,
                            &file.path,
                            position,
                            registry,
                            event_log,
                        );
                    }
                }
                TopLevelItem::Theorem(group) => {
                    if let Some(props) = &group.properties {
                        validate_and_register_tier2_theorem(
                            group.heading.as_ref(),
                            group.given.as_ref(),
                            group.where_.as_ref(),
                            &group.then,
                            group.iff.as_ref(),
                            group.aliases.as_ref(),
                            props,
                            &file.path,
                            position,
                            registry,
                            event_log,
                        );
                    }
                }
                TopLevelItem::Axiom(group) => {
                    if let Some(props) = &group.properties {
                        validate_and_register_tier2_theorem(
                            group.heading.as_ref(),
                            group.given.as_ref(),
                            group.where_.as_ref(),
                            &group.then,
                            group.iff.as_ref(),
                            group.aliases.as_ref(),
                            props,
                            &file.path,
                            position,
                            registry,
                            event_log,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    // 3. Inherit `Declares:` `StructureComponent` Tier 1 properties along `extends:` chains.
    propagate_inherited_structure_properties(files, registry);

    // 4. Populate secondary lookup indexes for fast Phase 2 queries.
    registry.stage5.build_indexes();
}

// =============================================================================
// Anonymous Binary Pattern & Target Key Extraction
// =============================================================================

pub(super) fn target_key_from_anonymous_pattern(
    pattern: &AnonymousBinaryPattern,
    registry: &SignatureRegistry,
) -> BinaryTargetKey {
    match pattern {
        AnonymousBinaryPattern::BinaryOperator(op) => {
            BinaryTargetKey::Operator(binary_operator_symbol(op))
        }
        AnonymousBinaryPattern::InfixCommand(cmd) => {
            let shape = shape_for_infix_command(cmd);
            BinaryTargetKey::Command(resolved_command_signature(&shape, registry))
        }
        AnonymousBinaryPattern::InfixSpec(spec) => {
            let shape = shape_for_infix_spec(spec);
            BinaryTargetKey::Command(resolved_command_signature(&shape, registry))
        }
        AnonymousBinaryPattern::QuotedSpec { operator, .. } => {
            BinaryTargetKey::QuotedSpec(operator.clone())
        }
        AnonymousBinaryPattern::PrefixCommand(cmd) => {
            let shape = shape_for_command_expression(cmd);
            BinaryTargetKey::Command(resolved_command_signature(&shape, registry))
        }
        AnonymousBinaryPattern::FunctionCall(name) => BinaryTargetKey::Function(name.clone()),
    }
}

fn format_target_key(key: &BinaryTargetKey) -> String {
    match key {
        BinaryTargetKey::Command(sig) => sig.clone(),
        BinaryTargetKey::QuotedSpec(op) => format!("\"{op}\""),
        BinaryTargetKey::Operator(op) => format!("_ {op} _"),
        BinaryTargetKey::Function(name) => format!("{name}(_, _)"),
    }
}

/// Checks if a top-level heading is itself a binary relation or binary operator
/// (infix command, infix spec, or 2-argument prefix command).
fn direct_binary_target_for_heading(
    heading: &CommandHeader,
    registry: &SignatureRegistry,
) -> Option<BinaryTargetKey> {
    let shape = shape_for_header(heading);
    let sig = resolved_command_signature(&shape, registry);
    match heading {
        CommandHeader::Infix(_) | CommandHeader::InfixSpec(_) => {
            Some(BinaryTargetKey::Command(sig))
        }
        CommandHeader::Command(_) => {
            // Check whether total primary parameters == 2.
            let shapes = shapes_for_header(heading);
            let is_binary = shapes
                .first()
                .is_some_and(|hs| hs.parameters.len() == 2);
            is_binary.then_some(BinaryTargetKey::Command(sig))
        }
        CommandHeader::Refined(_) => None,
    }
}

/// Extracts ordered tuple component names from a `Declares:`, `Refines:`,
/// `Defines:`, or `Realizes:` target (e.g. `G ::= (X, *, e)` -> `["X", "*", "e"]`).
fn item_tuple_components(item: &TopLevelItem) -> Vec<String> {
    let stmt = match item {
        TopLevelItem::Declares(g) => match &g.declares.argument {
            DeclaresTarget::Declaration(stmt) => Some(stmt),
            DeclaresTarget::Form(form) => return form_tuple_components(form),
        },
        TopLevelItem::Refines(g) => Some(&g.refines.argument),
        TopLevelItem::Defines(g) => Some(&g.defines.argument),
        TopLevelItem::Realizes(g) => Some(&g.realizes.argument),
        _ => None,
    };
    let Some(stmt) = stmt else {
        return Vec::new();
    };
    if let Some(exp) = &stmt.expansion {
        return is_subject_tuple_components(exp);
    }
    is_subject_tuple_components(&stmt.subject)
}

fn is_subject_tuple_components(subject: &IsSubject) -> Vec<String> {
    match &subject.kind {
        IsSubjectKind::Forms(forms) if forms.len() == 1 => match &forms[0] {
            IsSubjectForm::Form(form) => form_tuple_components(form),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn form_tuple_components(form: &FormOrDeclaration) -> Vec<String> {
    match &form.kind {
        FormOrDeclarationKind::TupleDeclaration { form: tuple, .. } => tuple
            .elements
            .iter()
            .map(|el| match el {
                TupleFormElement::Form(f) => primary_form_name(f),
                TupleFormElement::Operator(op) => op.text.clone(),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn primary_form_name(form: &FormOrDeclaration) -> String {
    match &form.kind {
        FormOrDeclarationKind::Name(n) => n.clone(),
        FormOrDeclarationKind::FunctionDeclaration { name, form } => {
            name.clone().unwrap_or_else(|| form.name.clone())
        }
        FormOrDeclarationKind::TupleDeclaration { name, .. }
        | FormOrDeclarationKind::SetDeclaration { name, .. } => name.clone().unwrap_or_default(),
        FormOrDeclarationKind::InfixOperator { operator, .. }
        | FormOrDeclarationKind::PrefixOperator { operator, .. }
        | FormOrDeclarationKind::PostfixOperator { operator, .. } => operator.text.clone(),
        FormOrDeclarationKind::MappingParameter { selector, .. } => selector.name().to_owned(),
    }
}

fn component_index_for_pattern(
    components: &[String],
    pattern: &BinaryTargetKey,
) -> Option<usize> {
    match pattern {
        BinaryTargetKey::Operator(op) => {
            let stropped = format!("`{op}`");
            components
                .iter()
                .position(|c| c == op || c == &stropped)
        }
        BinaryTargetKey::Function(name) => components.iter().position(|c| c == name),
        _ => None,
    }
}

// =============================================================================
// Local Labeled Clause Collection & Logical Skeleton Extraction
// =============================================================================

/// A normalized logical formula skeleton extracted from a `Theorem:`, `Axiom:`,
/// or local labeled clause (`[:label:]`) for canonical Tier 1 shape checking.
#[derive(Clone, Debug)]
struct LogicalSkeleton {
    /// Universally quantified / `given:` variables.
    vars: HashSet<String>,
    /// Context for resolving aliases / `Disambiguates:` inside this formula.
    var_types: HashMap<String, String>,
    /// Local expression aliases active inside the theorem/item.
    local_aliases: Vec<ExpressionAlias>,
    /// Premises (from `where:` and `if:`).
    premises: Vec<Clause>,
    /// Positive conclusion clauses (flattened across `then:` and `allOf:`).
    conclusions: Vec<Clause>,
    /// Biconditional pairs `(lhs, rhs)` from `then:`+`iff:` or `have:`/`iff:`.
    iff_pairs: Vec<(Clause, Clause)>,
}

/// Collects every labeled clause (`[:label:]`) inside an item's body sections
/// (`satisfies:`, `that:`, `expresses:`, `when:`).
fn collect_item_labeled_clauses(item: &TopLevelItem) -> HashMap<String, Clause> {
    let mut out = HashMap::new();
    let sections: Vec<&[Clause]> = match item {
        TopLevelItem::Declares(g) => vec![
            g.when.as_ref().map(|s| &s.arguments[..]).unwrap_or(&[]),
            g.satisfies.as_ref().map(|s| &s.arguments[..]).unwrap_or(&[]),
        ],
        TopLevelItem::Defines(g) => vec![
            g.when.as_ref().map(|s| &s.arguments[..]).unwrap_or(&[]),
            g.expresses.as_ref().map(|s| &s.arguments[..]).unwrap_or(&[]),
        ],
        TopLevelItem::Realizes(g) => vec![
            g.when.as_ref().map(|s| &s.arguments[..]).unwrap_or(&[]),
            g.expresses.as_ref().map(|s| &s.arguments[..]).unwrap_or(&[]),
        ],
        TopLevelItem::Refines(g) => vec![
            g.when.as_ref().map(|s| &s.arguments[..]).unwrap_or(&[]),
            g.satisfies.as_ref().map(|s| &s.arguments[..]).unwrap_or(&[]),
        ],
        TopLevelItem::States(g) => vec![
            g.when.as_ref().map(|s| &s.arguments[..]).unwrap_or(&[]),
            &g.that.arguments[..],
        ],
        _ => Vec::new(),
    };
    for clauses in sections {
        for clause in clauses {
            collect_labeled_clauses_recursive(clause, &mut out);
        }
    }
    out
}

fn collect_labeled_clauses_recursive(clause: &Clause, out: &mut HashMap<String, Clause>) {
    if let Some(label) = clause_heading_label(clause) {
        out.insert(label, clause.clone());
    }
    match clause {
        Clause::AllOf(g) => {
            for sub in &g.all_of.arguments {
                collect_labeled_clauses_recursive(sub, out);
            }
        }
        Clause::ForAll(g) => {
            for sub in &g.then.arguments {
                collect_labeled_clauses_recursive(sub, out);
            }
        }
        Clause::ForArbitrary(g) => {
            for sub in &g.then.arguments {
                collect_labeled_clauses_recursive(sub, out);
            }
        }
        Clause::Let(g) => {
            for sub in &g.then.arguments {
                collect_labeled_clauses_recursive(sub, out);
            }
        }
        Clause::If(g) => {
            for sub in &g.then.arguments {
                collect_labeled_clauses_recursive(sub, out);
            }
        }
        _ => {}
    }
}

fn clause_heading_label(clause: &Clause) -> Option<String> {
    match clause {
        Clause::Not(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::AllOf(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::Equivalently(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::AnyOf(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::OneOf(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::Exists(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::ExistsUnique(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::ForAll(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::ForArbitrary(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::Let(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::If(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::Iff(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::Piecewise(g) => g.heading.as_ref().map(|h| h.parts.join(".")),
        Clause::Declaration(stmt) => stmt.label.as_ref().map(|l| l.to_string()),
        Clause::Expression(expr) => match &expr.kind {
            ExpressionKind::Labeled { label, .. } => Some(label.to_string()),
            _ => None,
        },
    }
}

fn collect_item_aliases(item: &TopLevelItem) -> Vec<ExpressionAlias> {
    top_level_item_aliases(item)
        .into_iter()
        .flat_map(|s| &s.arguments)
        .filter_map(|a| match a {
            AliasItem::Alias(g) => match &g.alias.argument {
                AliasKind::Expression(e) => Some(e.clone()),
                AliasKind::SpecOperator(_) => None,
            },
        })
        .collect()
}

fn extract_skeleton_from_clause(
    clause: &Clause,
    initial_vars: &HashSet<String>,
    initial_var_types: &HashMap<String, String>,
    local_aliases: &[ExpressionAlias],
) -> LogicalSkeleton {
    let mut skel = LogicalSkeleton {
        vars: initial_vars.clone(),
        var_types: initial_var_types.clone(),
        local_aliases: local_aliases.to_vec(),
        premises: Vec::new(),
        conclusions: Vec::new(),
        iff_pairs: Vec::new(),
    };
    peel_clause_into_skeleton(clause, &mut skel);
    skel
}

fn extract_skeleton_from_theorem(thm: &RegisteredTheorem) -> LogicalSkeleton {
    let mut skel = LogicalSkeleton {
        vars: thm.heading_parameters.iter().cloned().collect(),
        var_types: HashMap::new(),
        local_aliases: thm.local_aliases.clone(),
        premises: Vec::new(),
        conclusions: Vec::new(),
        iff_pairs: Vec::new(),
    };
    for decl in &thm.given {
        record_decl_vars_and_types(decl, &mut skel.vars, &mut skel.var_types);
    }
    for cond in &thm.where_ {
        flatten_conjunct_clauses(cond, &mut skel.premises);
    }
    if !thm.iff.is_empty() && thm.then.len() == 1 && thm.iff.len() == 1 {
        skel.iff_pairs
            .push((thm.then[0].clone(), thm.iff[0].clone()));
    } else if !thm.iff.is_empty() && !thm.then.is_empty() {
        let lhs = if thm.then.len() == 1 {
            thm.then[0].clone()
        } else {
            Clause::AllOf(AllOfGroup {
                heading: None,
                all_of: AllOfSection {
                    arguments: OneOrMore::new(thm.then[0].clone(), thm.then[1..].to_vec()),
                },
            })
        };
        let rhs = if thm.iff.len() == 1 {
            thm.iff[0].clone()
        } else {
            Clause::AllOf(AllOfGroup {
                heading: None,
                all_of: AllOfSection {
                    arguments: OneOrMore::new(thm.iff[0].clone(), thm.iff[1..].to_vec()),
                },
            })
        };
        skel.iff_pairs.push((lhs, rhs));
    } else {
        for c in &thm.then {
            peel_clause_into_skeleton(c, &mut skel);
        }
    }
    skel
}

fn record_decl_vars_and_types(
    decl: &DeclarationStatement,
    vars: &mut HashSet<String>,
    var_types: &mut HashMap<String, String>,
) {
    let subjects = declaration_subject_keys(decl);
    for s in &subjects {
        vars.insert(s.clone());
    }
    if let Some(DeclarationRelation::Is(ty)) = &decl.relation
        && let Some((_, sig)) = key_for_type_expression(ty)
    {
        for s in subjects {
            var_types.insert(s, sig.clone());
        }
    }
}

fn flatten_conjunct_clauses(clause: &Clause, out: &mut Vec<Clause>) {
    match clause {
        Clause::AllOf(g) => {
            for sub in &g.all_of.arguments {
                flatten_conjunct_clauses(sub, out);
            }
        }
        other => out.push(other.clone()),
    }
}

fn peel_clause_into_skeleton(clause: &Clause, skel: &mut LogicalSkeleton) {
    match clause {
        Clause::ForAll(g) => {
            for b in &g.for_all.arguments {
                let BindingOrSpec::Declaration(decl) = b;
                record_decl_vars_and_types(decl, &mut skel.vars, &mut skel.var_types);
            }
            if let Some(w) = &g.where_ {
                for c in &w.arguments {
                    flatten_conjunct_clauses(c, &mut skel.premises);
                }
            }
            for c in &g.then.arguments {
                peel_clause_into_skeleton(c, skel);
            }
        }
        Clause::ForArbitrary(g) => {
            for b in &g.for_arbitrary.arguments {
                let BindingOrSpec::Declaration(decl) = b;
                record_decl_vars_and_types(decl, &mut skel.vars, &mut skel.var_types);
            }
            if let Some(w) = &g.where_ {
                for c in &w.arguments {
                    flatten_conjunct_clauses(c, &mut skel.premises);
                }
            }
            for c in &g.then.arguments {
                peel_clause_into_skeleton(c, skel);
            }
        }
        Clause::If(g) => {
            for p in &g.if_.arguments {
                flatten_conjunct_clauses(p, &mut skel.premises);
            }
            for c in &g.then.arguments {
                peel_clause_into_skeleton(c, skel);
            }
        }
        Clause::Iff(g) => {
            if g.iff.arguments.len() == 1 && g.then.arguments.len() == 1 {
                skel.iff_pairs
                    .push((g.then.arguments[0].clone(), g.iff.arguments[0].clone()));
            } else {
                let lhs = Clause::AllOf(AllOfGroup {
                    heading: None,
                    all_of: AllOfSection {
                        arguments: g.then.arguments.clone(),
                    },
                });
                let rhs = Clause::AllOf(AllOfGroup {
                    heading: None,
                    all_of: AllOfSection {
                        arguments: g.iff.arguments.clone(),
                    },
                });
                skel.iff_pairs.push((lhs, rhs));
            }
        }
        Clause::Equivalently(g) if g.equivalently.arguments.len() == 2 => {
            skel.iff_pairs.push((
                g.equivalently.arguments[0].clone(),
                g.equivalently.arguments[1].clone(),
            ));
        }
        Clause::AllOf(g) => {
            for c in &g.all_of.arguments {
                peel_clause_into_skeleton(c, skel);
            }
        }
        other => {
            skel.conclusions.push(other.clone());
        }
    }
}

// =============================================================================
// Tier 1 Validation & Canonical Shape Verification
// =============================================================================

fn validate_and_register_tier1_item(
    item: &TopLevelItem,
    heading: &CommandHeader,
    properties: &PropertiesSection,
    path: &Path,
    position: Option<SourcePosition>,
    registry: &mut SignatureRegistry,
    event_log: &mut EventLog,
) {
    let item_shape = shape_for_header(heading);
    let item_sig = resolved_command_signature(&item_shape, registry);
    let item_kind = match item {
        TopLevelItem::Declares(_) => Some(DefinitionKind::Declares),
        TopLevelItem::Defines(_) => Some(DefinitionKind::Defines),
        TopLevelItem::Realizes(_) => Some(DefinitionKind::Realizes),
        TopLevelItem::Refines(_) => Some(DefinitionKind::Refines),
        TopLevelItem::States(_) => Some(DefinitionKind::States),
        _ => None,
    };
    let tuple_components = item_tuple_components(item);
    let labeled_clauses = collect_item_labeled_clauses(item);
    let item_aliases = collect_item_aliases(item);

    // Collect heading / `when:` / `specifies:` variables & types for local `(:label:)` shape checks.
    let mut item_vars = HashSet::new();
    let mut item_var_types = HashMap::new();
    for hs in shapes_for_header(heading) {
        for p in hs.parameters {
            item_vars.insert(p);
        }
    }
    for comp in &tuple_components {
        item_vars.insert(comp.clone());
    }
    // Populate `item_var_types` from `when:` and `specifies:` so local `(:label:)`
    // shape verification can resolve `Disambiguates:` operators inside `satisfies:`/`that:`.
    let when_clauses: &[Clause] = match item {
        TopLevelItem::Declares(g) => g.when.as_ref().map(|w| &w.arguments[..]).unwrap_or(&[]),
        TopLevelItem::Defines(g) => g.when.as_ref().map(|w| &w.arguments[..]).unwrap_or(&[]),
        TopLevelItem::Realizes(g) => g.when.as_ref().map(|w| &w.arguments[..]).unwrap_or(&[]),
        TopLevelItem::Refines(g) => g.when.as_ref().map(|w| &w.arguments[..]).unwrap_or(&[]),
        TopLevelItem::States(g) => g.when.as_ref().map(|w| &w.arguments[..]).unwrap_or(&[]),
        _ => &[],
    };
    for clause in when_clauses {
        if let Clause::Expression(expr) = clause
            && let ExpressionKind::IsPredicate { subjects, ty } = &unwrap_expr(expr).kind
            && let Some((_, sig)) = key_for_type_expression(ty)
        {
            for subj in subjects {
                if let ExpressionKind::Name(n) = &unwrap_expr(subj).kind {
                    item_var_types.insert(n.clone(), sig.clone());
                }
            }
        }
    }

    let direct_target = direct_binary_target_for_heading(heading, registry);

    // Pre-scan whether `commutative:` appears for each target (so `identity:` can
    // accept a single-sided proof when `commutative:` is declared alongside it).
    let mut commutative_direct = false;
    let mut commutative_targets: HashSet<BinaryTargetKey> = HashSet::new();
    for entry in &properties.arguments {
        match entry {
            PropertyGroupEntry::Property(p)
                if matches!(p.kind, PropertyKind::Unary(UnaryPropertyKind::Commutative)) =>
            {
                commutative_direct = true;
            }
            PropertyGroupEntry::ForTarget(t) => {
                let tk = target_key_from_anonymous_pattern(&t.target, registry);
                if t.properties.iter().any(|p| {
                    matches!(p.kind, PropertyKind::Unary(UnaryPropertyKind::Commutative))
                }) {
                    commutative_targets.insert(tk);
                }
            }
            _ => {}
        }
    }

    for entry in &properties.arguments {
        match entry {
            PropertyGroupEntry::Automatic => {
                emit_error(
                    event_log,
                    path,
                    position,
                    "`. automatic:` is only allowed on `Theorem:` or `Axiom:` items",
                );
            }
            PropertyGroupEntry::Property(prop) => {
                let Some(ref target_key) = direct_target else {
                    emit_error(
                        event_log,
                        path,
                        position,
                        format!(
                            "Direct property `{}:` in `Appendix: . properties:` requires a binary `States:`, `Defines:`, `Realizes:`, or infix-spec `Declares:` item; use `. for: _ <op> _ / has:` on multi-component structures",
                            prop.kind.label()
                        ),
                    );
                    continue;
                };

                // Enforce relation-vs-operator kind matching.
                if matches!(item_kind, Some(DefinitionKind::Defines | DefinitionKind::Realizes))
                    && prop.kind.is_relation_property()
                {
                    emit_error(
                        event_log,
                        path,
                        position,
                        format!(
                            "Relation property `{}:` cannot be attached directly to a value-defining `{}` item",
                            prop.kind.label(),
                            item_kind.unwrap().label()
                        ),
                    );
                    continue;
                }
                if matches!(item_kind, Some(DefinitionKind::States))
                    && prop.kind.is_operator_property()
                {
                    emit_error(
                        event_log,
                        path,
                        position,
                        format!(
                            "Operator property `{}:` cannot be attached directly to a `States:` predicate",
                            prop.kind.label()
                        ),
                    );
                    continue;
                }

                if let Some((reg_kind, justifying_theorems)) = validate_single_property_entry(
                    prop,
                    target_key,
                    &tuple_components,
                    commutative_direct,
                    &labeled_clauses,
                    &item_vars,
                    &item_var_types,
                    &item_aliases,
                    path,
                    position,
                    registry,
                    event_log,
                ) {
                    registry
                        .stage5
                        .tier1_properties
                        .push(RegisteredTier1Property {
                            owner: PropertyOwnerKey::Global(target_key.clone()),
                            kind: reg_kind,
                            justifying_theorems,
                        });
                }
            }
            PropertyGroupEntry::ForTarget(targeted) => {
                let pattern_key = target_key_from_anonymous_pattern(&targeted.target, registry);
                let comp_idx = component_index_for_pattern(&tuple_components, &pattern_key);
                let is_struct_item = matches!(
                    item_kind,
                    Some(DefinitionKind::Declares | DefinitionKind::Refines)
                );
                let owner = if is_struct_item {
                    PropertyOwnerKey::StructureComponent {
                        type_signature: item_sig.clone(),
                        component_index: comp_idx,
                        pattern_key: pattern_key.clone(),
                    }
                } else {
                    PropertyOwnerKey::Global(pattern_key.clone())
                };
                let target_is_comm = commutative_targets.contains(&pattern_key);

                for prop in &targeted.properties {
                    if let Some((reg_kind, justifying_theorems)) = validate_single_property_entry(
                        prop,
                        &pattern_key,
                        &tuple_components,
                        target_is_comm,
                        &labeled_clauses,
                        &item_vars,
                        &item_var_types,
                        &item_aliases,
                        path,
                        position,
                        registry,
                        event_log,
                    ) {
                        registry
                            .stage5
                            .tier1_properties
                            .push(RegisteredTier1Property {
                                owner: owner.clone(),
                                kind: reg_kind,
                                justifying_theorems,
                            });
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_single_property_entry(
    prop: &PropertyEntry,
    target_key: &BinaryTargetKey,
    tuple_components: &[String],
    target_is_commutative: bool,
    labeled_clauses: &HashMap<String, Clause>,
    item_vars: &HashSet<String>,
    item_var_types: &HashMap<String, String>,
    item_aliases: &[ExpressionAlias],
    path: &Path,
    position: Option<SourcePosition>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) -> Option<(RegisteredTier1Kind, Vec<String>)> {
    let mut skeletons = Vec::new();
    let mut justifying_theorems = Vec::new();
    let mut had_citation_error = false;

    for citation in &prop.by {
        match citation {
            JustificationCitation::Label(label) => {
                let label_name = label.to_string();
                let Some(clause) = labeled_clauses.get(&label_name) else {
                    emit_error(
                        event_log,
                        path,
                        position,
                        format!(
                            "Property `{}:` cites unknown local label `(:{label_name}:)`",
                            prop.kind.label()
                        ),
                    );
                    had_citation_error = true;
                    continue;
                };
                skeletons.push(extract_skeleton_from_clause(
                    clause,
                    item_vars,
                    item_var_types,
                    item_aliases,
                ));
            }
            JustificationCitation::Expression(expr) => {
                let ExpressionKind::Command(cmd) = &unwrap_expr(expr).kind else {
                    emit_error(
                        event_log,
                        path,
                        position,
                        format!(
                            "Property `{}:` `by:` citation must be a theorem/axiom command or local `(:label:)`",
                            prop.kind.label()
                        ),
                    );
                    had_citation_error = true;
                    continue;
                };
                let shape = shape_for_command_expression(cmd);
                let sig = resolved_command_signature(&shape, registry);
                if let Some(def) = registry.definitions.get(&sig)
                    && def.kind == DefinitionKind::Conjecture
                {
                    emit_error(
                        event_log,
                        path,
                        position,
                        format!(
                            "Property `{}:` cannot be justified by Conjecture `{sig}`; cite a `Theorem:` or `Axiom:`",
                            prop.kind.label()
                        ),
                    );
                    had_citation_error = true;
                    continue;
                }
                let Some(thm) = registry.theorem_items.get(&sig) else {
                    emit_error(
                        event_log,
                        path,
                        position,
                        format!(
                            "Property `{}:` cites `{sig}`, which is not a registered `Theorem:` or `Axiom:`",
                            prop.kind.label()
                        ),
                    );
                    had_citation_error = true;
                    continue;
                };
                justifying_theorems.push(sig);
                skeletons.push(extract_skeleton_from_theorem(thm));
            }
        }
    }

    if had_citation_error || skeletons.is_empty() {
        return None;
    }

    let (shape_ok, reg_kind) = match &prop.kind {
        PropertyKind::Unary(u) => {
            let ok = verify_unary_property_shape(*u, target_key, &skeletons, registry);
            (ok, RegisteredTier1Kind::Unary(*u))
        }
        PropertyKind::ConverseOf(pat) => {
            let other_key = target_key_from_anonymous_pattern(pat, registry);
            let ok = verify_converse_shape(target_key, &other_key, &skeletons, registry);
            (ok, RegisteredTier1Kind::ConverseOf(other_key))
        }
        PropertyKind::StrictOf(pat) => {
            let non_strict_key = target_key_from_anonymous_pattern(pat, registry);
            let ok = verify_strict_of_shape(target_key, &non_strict_key, &skeletons, registry);
            (ok, RegisteredTier1Kind::StrictOf(non_strict_key))
        }
        PropertyKind::Identity(expr) => {
            let id_key = canonical_expression_key(unwrap_expr(expr));
            let ok = verify_identity_shape(
                target_key,
                &id_key,
                target_is_commutative,
                &skeletons,
                registry,
            );
            let id_spec = if let Some(idx) = tuple_components.iter().position(|c| c == &id_key) {
                IdentitySpec::Component {
                    index: idx,
                    fallback_key: id_key,
                }
            } else {
                IdentitySpec::ExprKey(id_key)
            };
            (ok, RegisteredTier1Kind::Identity(id_spec))
        }
    };

    if !shape_ok {
        emit_error(
            event_log,
            path,
            position,
            format!(
                "Cited `by:` theorem/label does not match the canonical `{}:` shape for `{}`",
                prop.kind.label(),
                format_target_key(target_key)
            ),
        );
        return None;
    }

    Some((reg_kind, justifying_theorems))
}

// -----------------------------------------------------------------------------
// Canonical Shape Matching Helpers for All 13 Tier 1 Properties
// -----------------------------------------------------------------------------

/// Normalized expression view used purely during canonical shape verification.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ShapeExpr {
    Var(String),
    Bin {
        op: BinaryTargetKey,
        left: Box<ShapeExpr>,
        right: Box<ShapeExpr>,
    },
    Atom(String),
}

/// Normalized proposition view used purely during canonical shape verification.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ShapeProp {
    Rel {
        rel: BinaryTargetKey,
        left: ShapeExpr,
        right: ShapeExpr,
    },
    Eq(ShapeExpr, ShapeExpr),
    Neq(ShapeExpr, ShapeExpr),
    Not(Box<ShapeProp>),
    AllOf(Vec<ShapeProp>),
    AnyOf(Vec<ShapeProp>),
    Iff(Box<ShapeProp>, Box<ShapeProp>),
}

fn expand_aliases_in_expr(expr: &Expression, aliases: &[ExpressionAlias]) -> Expression {
    if aliases.is_empty() {
        return expr.clone();
    }
    let mut ctx = TypeContext::default();
    ctx.set_local_expression_aliases(aliases.to_vec());
    let (expanded, _) = expand_local_aliases_in_expression(expr, &ctx);
    expanded
}

/// Resolves a symbolic binary operator `op` on operands with known types inside
/// a theorem/label skeleton via `Disambiguates:` and `Enables:`/`Requires:` rules.
fn resolve_skeleton_binary_op(
    op_sym: &str,
    left: &Expression,
    right: &Expression,
    skel: &LogicalSkeleton,
    registry: &SignatureRegistry,
) -> Vec<BinaryTargetKey> {
    let mut keys = vec![BinaryTargetKey::Operator(op_sym.to_owned())];
    let l_ty = match &unwrap_expr(left).kind {
        ExpressionKind::Name(n) => skel.var_types.get(n).cloned(),
        _ => None,
    };
    let r_ty = match &unwrap_expr(right).kind {
        ExpressionKind::Name(n) => skel.var_types.get(n).cloned(),
        _ => None,
    };
    let disamb_key = DisambiguationKey::BinaryOperator(op_sym.to_owned());
    for rule in &registry.disambiguations {
        if rule.key != disamb_key {
            continue;
        }
        for branch in &rule.branches {
            let mut branch_ok = true;
            for req in &branch.requirements {
                if let TypeFact::Is {
                    subject,
                    signature: req_sig,
                    ..
                } = req
                {
                    let operand_ty = if rule.parameters.first().map(String::as_str)
                        == Some(subject.as_str())
                    {
                        l_ty.as_deref()
                    } else if rule.parameters.get(1).map(String::as_str) == Some(subject.as_str()) {
                        r_ty.as_deref()
                    } else {
                        None
                    };
                    if let Some(actual_sig) = operand_ty
                        && actual_sig != req_sig
                    {
                        branch_ok = false;
                        break;
                    }
                }
            }
            if branch_ok {
                if let Some(k) = binary_target_from_expr(&branch.to, registry)
                    && !keys.contains(&k)
                {
                    keys.push(k);
                }
            }
        }
        if let Some(else_expr) = &rule.else_expression
            && let Some(k) = binary_target_from_expr(else_expr, registry)
            && !keys.contains(&k)
        {
            keys.push(k);
        }
    }
    keys
}

fn binary_target_from_expr(
    expr: &Expression,
    registry: &SignatureRegistry,
) -> Option<BinaryTargetKey> {
    match &unwrap_expr(expr).kind {
        ExpressionKind::InfixCommand { command, .. } => {
            let shape = shape_for_infix_command(command);
            Some(BinaryTargetKey::Command(resolved_command_signature(
                &shape, registry,
            )))
        }
        ExpressionKind::Command(cmd) => {
            let shape = shape_for_command_expression(cmd);
            Some(BinaryTargetKey::Command(resolved_command_signature(
                &shape, registry,
            )))
        }
        ExpressionKind::InfixSpecStatement { spec, .. } => {
            let shape = shape_for_infix_spec(spec);
            Some(BinaryTargetKey::Command(resolved_command_signature(
                &shape, registry,
            )))
        }
        ExpressionKind::Binary { operator, .. } => Some(BinaryTargetKey::Operator(
            binary_operator_symbol(operator),
        )),
        _ => None,
    }
}

fn shape_expr_from_ast(
    expr: &Expression,
    target_key: &BinaryTargetKey,
    skel: &LogicalSkeleton,
    registry: &SignatureRegistry,
) -> ShapeExpr {
    let expanded = expand_aliases_in_expr(expr, &skel.local_aliases);
    let e = unwrap_expr(&expanded);
    match &e.kind {
        ExpressionKind::Name(n) | ExpressionKind::InferredName(n) => {
            if skel.vars.contains(n) {
                ShapeExpr::Var(n.clone())
            } else {
                ShapeExpr::Atom(n.clone())
            }
        }
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => {
            let op_sym = binary_operator_symbol(operator);
            let candidates = resolve_skeleton_binary_op(&op_sym, left, right, skel, registry);
            let chosen = if candidates.contains(target_key) {
                target_key.clone()
            } else {
                BinaryTargetKey::Operator(op_sym)
            };
            ShapeExpr::Bin {
                op: chosen,
                left: Box::new(shape_expr_from_ast(left, target_key, skel, registry)),
                right: Box::new(shape_expr_from_ast(right, target_key, skel, registry)),
            }
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            let shape = shape_for_infix_command(command);
            let sig = resolved_command_signature(&shape, registry);
            ShapeExpr::Bin {
                op: BinaryTargetKey::Command(sig),
                left: Box::new(shape_expr_from_ast(left, target_key, skel, registry)),
                right: Box::new(shape_expr_from_ast(right, target_key, skel, registry)),
            }
        }
        ExpressionKind::Command(cmd) => {
            let args = command_expression_arguments(cmd);
            let shape = shape_for_command_expression(cmd);
            let sig = resolved_command_signature(&shape, registry);
            if args.len() == 2 {
                ShapeExpr::Bin {
                    op: BinaryTargetKey::Command(sig),
                    left: Box::new(shape_expr_from_ast(args[0], target_key, skel, registry)),
                    right: Box::new(shape_expr_from_ast(args[1], target_key, skel, registry)),
                }
            } else {
                ShapeExpr::Atom(canonical_expression_key(e))
            }
        }
        ExpressionKind::FunctionCall { name, arguments } if arguments.len() == 2 => ShapeExpr::Bin {
            op: BinaryTargetKey::Function(name.clone()),
            left: Box::new(shape_expr_from_ast(&arguments[0], target_key, skel, registry)),
            right: Box::new(shape_expr_from_ast(&arguments[1], target_key, skel, registry)),
        },
        _ => ShapeExpr::Atom(canonical_expression_key(e)),
    }
}

fn shape_prop_from_clause(
    clause: &Clause,
    target_key: &BinaryTargetKey,
    other_key: Option<&BinaryTargetKey>,
    skel: &LogicalSkeleton,
    registry: &SignatureRegistry,
) -> Option<ShapeProp> {
    match clause {
        Clause::Not(g) => Some(ShapeProp::Not(Box::new(shape_prop_from_clause(
            &g.not.argument,
            target_key,
            other_key,
            skel,
            registry,
        )?))),
        Clause::AllOf(g) => {
            let mut items = Vec::new();
            for c in &g.all_of.arguments {
                items.push(shape_prop_from_clause(c, target_key, other_key, skel, registry)?);
            }
            Some(ShapeProp::AllOf(items))
        }
        Clause::AnyOf(g) => {
            let mut items = Vec::new();
            for c in &g.any_of.arguments {
                items.push(shape_prop_from_clause(c, target_key, other_key, skel, registry)?);
            }
            Some(ShapeProp::AnyOf(items))
        }
        Clause::OneOf(g) => {
            let mut items = Vec::new();
            for c in &g.one_of.arguments {
                items.push(shape_prop_from_clause(c, target_key, other_key, skel, registry)?);
            }
            Some(ShapeProp::AnyOf(items))
        }
        Clause::Iff(g) if g.iff.arguments.len() == 1 && g.then.arguments.len() == 1 => {
            Some(ShapeProp::Iff(
                Box::new(shape_prop_from_clause(
                    &g.then.arguments[0],
                    target_key,
                    other_key,
                    skel,
                    registry,
                )?),
                Box::new(shape_prop_from_clause(
                    &g.iff.arguments[0],
                    target_key,
                    other_key,
                    skel,
                    registry,
                )?),
            ))
        }
        Clause::Declaration(stmt) => {
            if let Some(DeclarationRelation::InfixSpec { spec, target }) = &stmt.relation {
                let shape = shape_for_infix_spec(spec);
                let sig = resolved_command_signature(&shape, registry);
                let lhs_name = primary_subject_key(&stmt.subject);
                let lhs = if skel.vars.contains(&lhs_name) {
                    ShapeExpr::Var(lhs_name)
                } else {
                    ShapeExpr::Atom(lhs_name)
                };
                let rhs = shape_expr_from_ast(target, target_key, skel, registry);
                return Some(ShapeProp::Rel {
                    rel: BinaryTargetKey::Command(sig),
                    left: lhs,
                    right: rhs,
                });
            }
            if let Some(DeclarationRelation::Spec { operator, target }) = &stmt.relation {
                let lhs_name = primary_subject_key(&stmt.subject);
                let lhs = if skel.vars.contains(&lhs_name) {
                    ShapeExpr::Var(lhs_name)
                } else {
                    ShapeExpr::Atom(lhs_name)
                };
                let rhs = shape_expr_from_ast(target, target_key, skel, registry);
                return Some(ShapeProp::Rel {
                    rel: BinaryTargetKey::QuotedSpec(operator.clone()),
                    left: lhs,
                    right: rhs,
                });
            }
            None
        }
        Clause::Expression(expr) => {
            let expanded = expand_aliases_in_expr(expr, &skel.local_aliases);
            let e = unwrap_expr(&expanded);
            match &e.kind {
                ExpressionKind::Binary {
                    left,
                    operator,
                    right,
                } => {
                    let op_sym = binary_operator_symbol(operator);
                    let l = shape_expr_from_ast(left, target_key, skel, registry);
                    let r = shape_expr_from_ast(right, target_key, skel, registry);
                    match op_sym.as_str() {
                        "=" => Some(ShapeProp::Eq(l, r)),
                        "!=" => Some(ShapeProp::Neq(l, r)),
                        _ => {
                            let cands =
                                resolve_skeleton_binary_op(&op_sym, left, right, skel, registry);
                            let rel = if cands.contains(target_key) {
                                target_key.clone()
                            } else if let Some(ok) = other_key
                                && cands.contains(ok)
                            {
                                ok.clone()
                            } else {
                                BinaryTargetKey::Operator(op_sym)
                            };
                            Some(ShapeProp::Rel {
                                rel,
                                left: l,
                                right: r,
                            })
                        }
                    }
                }
                ExpressionKind::InfixCommand {
                    left,
                    command,
                    right,
                } => {
                    let shape = shape_for_infix_command(command);
                    let sig = resolved_command_signature(&shape, registry);
                    Some(ShapeProp::Rel {
                        rel: BinaryTargetKey::Command(sig),
                        left: shape_expr_from_ast(left, target_key, skel, registry),
                        right: shape_expr_from_ast(right, target_key, skel, registry),
                    })
                }
                ExpressionKind::InfixSpecStatement {
                    subjects,
                    spec,
                    right,
                } if subjects.len() == 1 => {
                    let shape = shape_for_infix_spec(spec);
                    let sig = resolved_command_signature(&shape, registry);
                    Some(ShapeProp::Rel {
                        rel: BinaryTargetKey::Command(sig),
                        left: shape_expr_from_ast(&subjects[0], target_key, skel, registry),
                        right: shape_expr_from_ast(right, target_key, skel, registry),
                    })
                }
                ExpressionKind::SpecPredicate {
                    subjects,
                    operator,
                    target,
                } if subjects.len() == 1 => Some(ShapeProp::Rel {
                    rel: BinaryTargetKey::QuotedSpec(operator.clone()),
                    left: shape_expr_from_ast(&subjects[0], target_key, skel, registry),
                    right: shape_expr_from_ast(target, target_key, skel, registry),
                }),
                ExpressionKind::SpecStatement(stmt) => {
                    let lhs = shape_expr_from_ast(&stmt.subject, target_key, skel, registry);
                    let rhs = if skel.vars.contains(&stmt.name) {
                        ShapeExpr::Var(stmt.name.clone())
                    } else {
                        ShapeExpr::Atom(stmt.name.clone())
                    };
                    Some(ShapeProp::Rel {
                        rel: BinaryTargetKey::QuotedSpec(stmt.operator.clone()),
                        left: lhs,
                        right: rhs,
                    })
                }
                ExpressionKind::Command(cmd) => {
                    let args = command_expression_arguments(cmd);
                    if args.len() == 2 {
                        let shape = shape_for_command_expression(cmd);
                        let sig = resolved_command_signature(&shape, registry);
                        Some(ShapeProp::Rel {
                            rel: BinaryTargetKey::Command(sig),
                            left: shape_expr_from_ast(args[0], target_key, skel, registry),
                            right: shape_expr_from_ast(args[1], target_key, skel, registry),
                        })
                    } else {
                        None
                    }
                }
                ExpressionKind::FunctionCall { name, arguments } if arguments.len() == 2 => {
                    Some(ShapeProp::Rel {
                        rel: BinaryTargetKey::Function(name.clone()),
                        left: shape_expr_from_ast(&arguments[0], target_key, skel, registry),
                        right: shape_expr_from_ast(&arguments[1], target_key, skel, registry),
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn shape_rel_vars<'a>(prop: &'a ShapeProp, expected_rel: &BinaryTargetKey) -> Option<(&'a str, &'a str)> {
    match prop {
        ShapeProp::Rel {
            rel,
            left: ShapeExpr::Var(a),
            right: ShapeExpr::Var(b),
        } if rel == expected_rel => Some((a.as_str(), b.as_str())),
        _ => None,
    }
}

fn shape_eq_vars<'a>(prop: &'a ShapeProp) -> Option<(&'a str, &'a str)> {
    match prop {
        ShapeProp::Eq(ShapeExpr::Var(a), ShapeExpr::Var(b)) => Some((a.as_str(), b.as_str())),
        _ => None,
    }
}

fn shape_neq_vars<'a>(prop: &'a ShapeProp) -> Option<(&'a str, &'a str)> {
    match prop {
        ShapeProp::Neq(ShapeExpr::Var(a), ShapeExpr::Var(b)) => Some((a.as_str(), b.as_str())),
        ShapeProp::Not(inner) => shape_eq_vars(inner),
        _ => None,
    }
}

fn flatten_shape_all(prop: &ShapeProp, out: &mut Vec<ShapeProp>) {
    match prop {
        ShapeProp::AllOf(items) => {
            for i in items {
                flatten_shape_all(i, out);
            }
        }
        other => out.push(other.clone()),
    }
}

fn verify_unary_property_shape(
    kind: UnaryPropertyKind,
    target_key: &BinaryTargetKey,
    skeletons: &[LogicalSkeleton],
    registry: &SignatureRegistry,
) -> bool {
    for skel in skeletons {
        let premises: Vec<ShapeProp> = skel
            .premises
            .iter()
            .filter_map(|c| shape_prop_from_clause(c, target_key, None, skel, registry))
            .collect();
        let conclusions: Vec<ShapeProp> = skel
            .conclusions
            .iter()
            .filter_map(|c| shape_prop_from_clause(c, target_key, None, skel, registry))
            .collect();

        match kind {
            UnaryPropertyKind::Reflexive => {
                if conclusions.iter().any(|c| {
                    shape_rel_vars(c, target_key).is_some_and(|(a, b)| a == b)
                }) {
                    return true;
                }
            }
            UnaryPropertyKind::Irreflexive => {
                if conclusions.iter().any(|c| {
                    matches!(c, ShapeProp::Not(inner) if shape_rel_vars(inner, target_key).is_some_and(|(a, b)| a == b))
                }) {
                    return true;
                }
                // Also accept `if: a R b / then: a != b` as a valid irreflexivity form.
                if premises.iter().any(|p| {
                    shape_rel_vars(p, target_key).is_some_and(|(a, b)| {
                        a != b
                            && conclusions.iter().any(|c| {
                                shape_neq_vars(c)
                                    .is_some_and(|(x, y)| (x == a && y == b) || (x == b && y == a))
                            })
                    })
                }) {
                    return true;
                }
            }
            UnaryPropertyKind::Symmetric => {
                // `R(a, b) => R(b, a)`
                if premises.iter().any(|p| {
                    shape_rel_vars(p, target_key).is_some_and(|(a, b)| {
                        a != b
                            && conclusions
                                .iter()
                                .any(|c| shape_rel_vars(c, target_key) == Some((b, a)))
                    })
                }) {
                    return true;
                }
                // Or `Iff(R(a, b), R(b, a))`
                for (l_c, r_c) in &skel.iff_pairs {
                    if let (Some(lp), Some(rp)) = (
                        shape_prop_from_clause(l_c, target_key, None, skel, registry),
                        shape_prop_from_clause(r_c, target_key, None, skel, registry),
                    ) && let (Some((a, b)), Some((c, d))) =
                        (shape_rel_vars(&lp, target_key), shape_rel_vars(&rp, target_key))
                        && a != b
                        && c == b
                        && d == a
                    {
                        return true;
                    }
                }
            }
            UnaryPropertyKind::Asymmetric => {
                if premises.iter().any(|p| {
                    shape_rel_vars(p, target_key).is_some_and(|(a, b)| {
                        a != b
                            && conclusions.iter().any(|c| {
                                matches!(c, ShapeProp::Not(inner) if shape_rel_vars(inner, target_key) == Some((b, a)))
                            })
                    })
                }) {
                    return true;
                }
            }
            UnaryPropertyKind::Antisymmetric => {
                for p1 in &premises {
                    let Some((a, b)) = shape_rel_vars(p1, target_key) else {
                        continue;
                    };
                    if a == b {
                        continue;
                    }
                    let has_rev = premises
                        .iter()
                        .any(|p2| shape_rel_vars(p2, target_key) == Some((b, a)));
                    let has_eq = conclusions.iter().any(|c| {
                        shape_eq_vars(c)
                            .is_some_and(|(x, y)| (x == a && y == b) || (x == b && y == a))
                    });
                    if has_rev && has_eq {
                        return true;
                    }
                }
                // Also accept `a = b iff (a R b and b R a)` (either side ordering).
                for (l_c, r_c) in &skel.iff_pairs {
                    if let (Some(lp), Some(rp)) = (
                        shape_prop_from_clause(l_c, target_key, None, skel, registry),
                        shape_prop_from_clause(r_c, target_key, None, skel, registry),
                    ) {
                        for (eq_side, rel_side) in [(&lp, &rp), (&rp, &lp)] {
                            let Some((a, b)) = shape_eq_vars(eq_side) else {
                                continue;
                            };
                            if a == b {
                                continue;
                            }
                            let mut parts = Vec::new();
                            flatten_shape_all(rel_side, &mut parts);
                            let has_ab = parts
                                .iter()
                                .any(|p| shape_rel_vars(p, target_key) == Some((a, b)));
                            let has_ba = parts
                                .iter()
                                .any(|p| shape_rel_vars(p, target_key) == Some((b, a)));
                            if has_ab && has_ba {
                                return true;
                            }
                        }
                    }
                }
            }
            UnaryPropertyKind::Transitive => {
                for p1 in &premises {
                    let Some((a, b)) = shape_rel_vars(p1, target_key) else {
                        continue;
                    };
                    if a == b {
                        continue;
                    }
                    for p2 in &premises {
                        let Some((b2, c)) = shape_rel_vars(p2, target_key) else {
                            continue;
                        };
                        if b2 == b && c != b && c != a {
                            if conclusions
                                .iter()
                                .any(|con| shape_rel_vars(con, target_key) == Some((a, c)))
                            {
                                return true;
                            }
                        }
                    }
                }
            }
            UnaryPropertyKind::Total => {
                for c in &conclusions {
                    if let ShapeProp::AnyOf(branches) = c {
                        // Look for {R(a, b), R(b, a)} or {R(a, b), a = b, R(b, a)}.
                        let rels: Vec<(&str, &str)> = branches
                            .iter()
                            .filter_map(|b| shape_rel_vars(b, target_key))
                            .collect();
                        for &(a, b) in &rels {
                            if a == b {
                                continue;
                            }
                            if rels.contains(&(b, a)) {
                                if branches.len() == 2 {
                                    return true;
                                }
                                if branches.len() == 3
                                    && branches.iter().any(|br| {
                                        shape_eq_vars(br).is_some_and(|(x, y)| {
                                            (x == a && y == b) || (x == b && y == a)
                                        })
                                    })
                                {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
            UnaryPropertyKind::Commutative => {
                for c in &conclusions {
                    if let ShapeProp::Eq(
                        ShapeExpr::Bin {
                            op: op1,
                            left: l1,
                            right: r1,
                        },
                        ShapeExpr::Bin {
                            op: op2,
                            left: l2,
                            right: r2,
                        },
                    ) = c
                        && op1 == target_key
                        && op2 == target_key
                        && let (
                            ShapeExpr::Var(a),
                            ShapeExpr::Var(b),
                            ShapeExpr::Var(c_v),
                            ShapeExpr::Var(d_v),
                        ) = (&**l1, &**r1, &**l2, &**r2)
                        && a != b
                        && c_v == b
                        && d_v == a
                    {
                        return true;
                    }
                }
            }
            UnaryPropertyKind::Associative => {
                for c in &conclusions {
                    if let ShapeProp::Eq(lhs, rhs) = c
                        && (is_assoc_pair(lhs, rhs, target_key)
                            || is_assoc_pair(rhs, lhs, target_key))
                    {
                        return true;
                    }
                }
            }
            UnaryPropertyKind::Idempotent => {
                for c in &conclusions {
                    if let ShapeProp::Eq(lhs, rhs) = c
                        && (is_idemp_pair(lhs, rhs, target_key)
                            || is_idemp_pair(rhs, lhs, target_key))
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn is_assoc_pair(left_nested: &ShapeExpr, right_nested: &ShapeExpr, op: &BinaryTargetKey) -> bool {
    let ShapeExpr::Bin {
        op: op1,
        left: l_outer,
        right: r_outer,
    } = left_nested
    else {
        return false;
    };
    let ShapeExpr::Bin {
        op: op2,
        left: a_l,
        right: b_l,
    } = &**l_outer
    else {
        return false;
    };
    let ShapeExpr::Bin {
        op: op3,
        left: a_r,
        right: r_inner,
    } = right_nested
    else {
        return false;
    };
    let ShapeExpr::Bin {
        op: op4,
        left: b_r,
        right: c_r,
    } = &**r_inner
    else {
        return false;
    };
    if op1 != op || op2 != op || op3 != op || op4 != op {
        return false;
    }
    if let (
        ShapeExpr::Var(a1),
        ShapeExpr::Var(b1),
        ShapeExpr::Var(c1),
        ShapeExpr::Var(a2),
        ShapeExpr::Var(b2),
        ShapeExpr::Var(c2),
    ) = (&**a_l, &**b_l, &**r_outer, &**a_r, &**b_r, &**c_r)
    {
        a1 != b1 && b1 != c1 && a1 != c1 && a1 == a2 && b1 == b2 && c1 == c2
    } else {
        false
    }
}

fn is_idemp_pair(bin_side: &ShapeExpr, var_side: &ShapeExpr, op: &BinaryTargetKey) -> bool {
    matches!(
        (bin_side, var_side),
        (
            ShapeExpr::Bin {
                op: op1,
                left,
                right,
            },
            ShapeExpr::Var(v)
        ) if op1 == op
            && matches!(&**left, ShapeExpr::Var(a) if a == v)
            && matches!(&**right, ShapeExpr::Var(b) if b == v)
    )
}

fn verify_converse_shape(
    target_key: &BinaryTargetKey,
    other_key: &BinaryTargetKey,
    skeletons: &[LogicalSkeleton],
    registry: &SignatureRegistry,
) -> bool {
    let mut fwd_ok = false;
    let mut rev_ok = false;
    for skel in skeletons {
        for (l_c, r_c) in &skel.iff_pairs {
            if let (Some(lp), Some(rp)) = (
                shape_prop_from_clause(l_c, target_key, Some(other_key), skel, registry),
                shape_prop_from_clause(r_c, target_key, Some(other_key), skel, registry),
            ) {
                if is_converse_pair(&lp, &rp, target_key, other_key)
                    || is_converse_pair(&rp, &lp, target_key, other_key)
                {
                    return true;
                }
            }
        }
        let premises: Vec<ShapeProp> = skel
            .premises
            .iter()
            .filter_map(|c| shape_prop_from_clause(c, target_key, Some(other_key), skel, registry))
            .collect();
        let conclusions: Vec<ShapeProp> = skel
            .conclusions
            .iter()
            .filter_map(|c| shape_prop_from_clause(c, target_key, Some(other_key), skel, registry))
            .collect();
        for p in &premises {
            for c in &conclusions {
                if is_converse_pair(p, c, target_key, other_key) {
                    fwd_ok = true;
                }
                if is_converse_pair(c, p, target_key, other_key) {
                    rev_ok = true;
                }
            }
        }
    }
    fwd_ok && rev_ok
}

fn is_converse_pair(
    left_prop: &ShapeProp,
    right_prop: &ShapeProp,
    r1: &BinaryTargetKey,
    r2: &BinaryTargetKey,
) -> bool {
    matches!(
        (shape_rel_vars(left_prop, r1), shape_rel_vars(right_prop, r2)),
        (Some((a, b)), Some((c, d))) if a != b && c == b && d == a
    )
}

fn verify_strict_of_shape(
    strict_key: &BinaryTargetKey,
    non_strict_key: &BinaryTargetKey,
    skeletons: &[LogicalSkeleton],
    registry: &SignatureRegistry,
) -> bool {
    let mut fwd_nonstrict = false;
    let mut fwd_neq = false;
    let mut rev_ok = false;

    for skel in skeletons {
        for (l_c, r_c) in &skel.iff_pairs {
            if let (Some(lp), Some(rp)) = (
                shape_prop_from_clause(l_c, strict_key, Some(non_strict_key), skel, registry),
                shape_prop_from_clause(r_c, strict_key, Some(non_strict_key), skel, registry),
            ) {
                if is_strict_iff_pair(&lp, &rp, strict_key, non_strict_key)
                    || is_strict_iff_pair(&rp, &lp, strict_key, non_strict_key)
                {
                    return true;
                }
            }
        }
        let premises: Vec<ShapeProp> = skel
            .premises
            .iter()
            .filter_map(|c| {
                shape_prop_from_clause(c, strict_key, Some(non_strict_key), skel, registry)
            })
            .collect();
        let mut conclusions = Vec::new();
        for c in &skel.conclusions {
            if let Some(p) =
                shape_prop_from_clause(c, strict_key, Some(non_strict_key), skel, registry)
            {
                flatten_shape_all(&p, &mut conclusions);
            }
        }

        // Forward: strict(a, b) => non_strict(a, b) and a != b.
        for p in &premises {
            if let Some((a, b)) = shape_rel_vars(p, strict_key)
                && a != b
            {
                if conclusions
                    .iter()
                    .any(|c| shape_rel_vars(c, non_strict_key) == Some((a, b)))
                {
                    fwd_nonstrict = true;
                }
                if conclusions.iter().any(|c| {
                    shape_neq_vars(c)
                        .is_some_and(|(x, y)| (x == a && y == b) || (x == b && y == a))
                }) {
                    fwd_neq = true;
                }
            }
        }
        // Reverse: non_strict(a, b), a != b => strict(a, b).
        for p in &premises {
            if let Some((a, b)) = shape_rel_vars(p, non_strict_key)
                && a != b
            {
                let has_neq = premises.iter().any(|p2| {
                    shape_neq_vars(p2)
                        .is_some_and(|(x, y)| (x == a && y == b) || (x == b && y == a))
                });
                let has_strict = conclusions
                    .iter()
                    .any(|c| shape_rel_vars(c, strict_key) == Some((a, b)));
                if has_neq && has_strict {
                    rev_ok = true;
                }
            }
        }
    }

    fwd_nonstrict && fwd_neq && rev_ok
}

fn is_strict_iff_pair(
    strict_side: &ShapeProp,
    conj_side: &ShapeProp,
    strict_key: &BinaryTargetKey,
    non_strict_key: &BinaryTargetKey,
) -> bool {
    let Some((a, b)) = shape_rel_vars(strict_side, strict_key) else {
        return false;
    };
    if a == b {
        return false;
    }
    let mut parts = Vec::new();
    flatten_shape_all(conj_side, &mut parts);
    let has_ns = parts
        .iter()
        .any(|p| shape_rel_vars(p, non_strict_key) == Some((a, b)));
    let has_neq = parts.iter().any(|p| {
        shape_neq_vars(p).is_some_and(|(x, y)| (x == a && y == b) || (x == b && y == a))
    });
    parts.len() == 2 && has_ns && has_neq
}

fn verify_identity_shape(
    op_key: &BinaryTargetKey,
    identity_key: &str,
    target_is_commutative: bool,
    skeletons: &[LogicalSkeleton],
    registry: &SignatureRegistry,
) -> bool {
    let mut left_ok = false;
    let mut right_ok = false;

    for skel in skeletons {
        let mut conclusions = Vec::new();
        for c in &skel.conclusions {
            if let Some(p) = shape_prop_from_clause(c, op_key, None, skel, registry) {
                flatten_shape_all(&p, &mut conclusions);
            }
        }
        for c in &conclusions {
            if let ShapeProp::Eq(lhs, rhs) = c {
                if is_left_identity_eq(lhs, rhs, op_key, identity_key)
                    || is_left_identity_eq(rhs, lhs, op_key, identity_key)
                {
                    left_ok = true;
                }
                if is_right_identity_eq(lhs, rhs, op_key, identity_key)
                    || is_right_identity_eq(rhs, lhs, op_key, identity_key)
                {
                    right_ok = true;
                }
            }
        }
    }

    (left_ok && right_ok) || (target_is_commutative && (left_ok || right_ok))
}

fn shape_expr_matches_key(expr: &ShapeExpr, expected: &str) -> bool {
    match expr {
        ShapeExpr::Atom(k) | ShapeExpr::Var(k) => k == expected,
        _ => false,
    }
}

fn is_left_identity_eq(
    bin_side: &ShapeExpr,
    var_side: &ShapeExpr,
    op: &BinaryTargetKey,
    id_key: &str,
) -> bool {
    matches!(
        (bin_side, var_side),
        (
            ShapeExpr::Bin {
                op: op1,
                left,
                right,
            },
            ShapeExpr::Var(a)
        ) if op1 == op
            && shape_expr_matches_key(left, id_key)
            && matches!(&**right, ShapeExpr::Var(b) if b == a)
            && a != id_key
    )
}

fn is_right_identity_eq(
    bin_side: &ShapeExpr,
    var_side: &ShapeExpr,
    op: &BinaryTargetKey,
    id_key: &str,
) -> bool {
    matches!(
        (bin_side, var_side),
        (
            ShapeExpr::Bin {
                op: op1,
                left,
                right,
            },
            ShapeExpr::Var(a)
        ) if op1 == op
            && matches!(&**left, ShapeExpr::Var(b) if b == a)
            && shape_expr_matches_key(right, id_key)
            && a != id_key
    )
}

// =============================================================================
// Structure Inheritance along `extends:` Chains
// =============================================================================

fn propagate_inherited_structure_properties(
    files: &[ParsedSourceFile],
    registry: &mut SignatureRegistry,
) {
    // Collect direct `(sub_sig, super_sig, via_component_mapping)` edges from `Declares:`.
    let mut edges: Vec<(String, String, Vec<Option<usize>>)> = Vec::new();
    for file in files {
        for item in &file.document.items {
            let TopLevelItem::Declares(group) = item else {
                continue;
            };
            let sub_sig = resolved_command_signature(&shape_for_header(&group.heading), registry);
            let sub_components = item_tuple_components(item);

            // Inline extends on `Declares: G ::= (X, *, e) is \monoid via (X, *, e)`
            if let DeclaresTarget::Declaration(stmt) = &group.declares.argument
                && let Some(DeclarationRelation::Is(ty)) = &stmt.relation
            {
                let mapping = build_via_component_mapping(
                    group.declares.via.as_ref(),
                    &sub_components,
                );
                for super_sig in supertype_signatures_for_type_expression(ty, registry) {
                    edges.push((sub_sig.clone(), super_sig, mapping.clone()));
                }
            }
            // Explicit `extends:` section
            if let Some(extends) = &group.extends {
                for ext in &extends.arguments {
                    if let Some(DeclarationRelation::Is(ty)) = &ext.statement.relation {
                        let mapping =
                            build_via_component_mapping(ext.via.as_ref(), &sub_components);
                        for super_sig in supertype_signatures_for_type_expression(ty, registry) {
                            edges.push((sub_sig.clone(), super_sig, mapping.clone()));
                        }
                    }
                }
            }
            // Multi-view subtype declarations in `specifies:` (e.g. rings extending two monoids)
            if let Some(specifies) = &group.specifies {
                for spec_item in &specifies.arguments {
                    let mut current = spec_item;
                    while let IsOrViaItem::Labeled { item: inner, .. } = current {
                        current = inner;
                    }
                    if let IsOrViaItem::IsVia(is_via) = current {
                        let mapping =
                            build_via_component_mapping(Some(&is_via.via), &sub_components);
                        for super_sig in
                            supertype_signatures_for_type_expression(&is_via.is_statement.ty, registry)
                        {
                            edges.push((sub_sig.clone(), super_sig, mapping.clone()));
                        }
                    }
                }
            }
        }
    }

    if edges.is_empty() {
        return;
    }

    // Fixed-point propagation (bounded to prevent cycles).
    for _ in 0..16 {
        let mut additions = Vec::new();
        for (sub_sig, super_sig, mapping) in &edges {
            for prop in &registry.stage5.tier1_properties {
                let PropertyOwnerKey::StructureComponent {
                    type_signature,
                    component_index,
                    pattern_key,
                } = &prop.owner
                else {
                    continue;
                };
                if type_signature != super_sig {
                    continue;
                }
                let mapped_comp = component_index
                    .and_then(|idx| mapping.get(idx).copied().flatten())
                    .or(*component_index);
                let mapped_kind = match &prop.kind {
                    RegisteredTier1Kind::Identity(IdentitySpec::Component {
                        index,
                        fallback_key,
                    }) => {
                        let new_idx = mapping
                            .get(*index)
                            .copied()
                            .flatten()
                            .unwrap_or(*index);
                        RegisteredTier1Kind::Identity(IdentitySpec::Component {
                            index: new_idx,
                            fallback_key: fallback_key.clone(),
                        })
                    }
                    other => other.clone(),
                };
                let new_owner = PropertyOwnerKey::StructureComponent {
                    type_signature: sub_sig.clone(),
                    component_index: mapped_comp,
                    pattern_key: pattern_key.clone(),
                };
                let already = registry.stage5.tier1_properties.iter().any(|existing| {
                    existing.owner == new_owner && existing.kind == mapped_kind
                }) || additions.iter().any(|existing: &RegisteredTier1Property| {
                    existing.owner == new_owner && existing.kind == mapped_kind
                });
                if !already {
                    additions.push(RegisteredTier1Property {
                        owner: new_owner,
                        kind: mapped_kind,
                        justifying_theorems: prop.justifying_theorems.clone(),
                    });
                }
            }
        }
        if additions.is_empty() {
            break;
        }
        registry.stage5.tier1_properties.extend(additions);
    }
}

fn supertype_signatures_for_type_expression(
    ty: &TypeExpression,
    registry: &SignatureRegistry,
) -> Vec<String> {
    match ty {
        TypeExpression::Command(command) => {
            vec![resolved_command_signature(
                &shape_for_command_expression(command),
                registry,
            )]
        }
        TypeExpression::RefinedCommand(refined) => {
            let mut sigs = Vec::new();
            let shape = shape_for_refined_command_expression(refined);
            let refined_sig = resolved_command_signature(&shape, registry);
            sigs.push(refined_sig.clone());
            if let Some((_, base_tail)) = refined_sig.rsplit_once("::") {
                let base_sig = format!("\\{base_tail}");
                if !sigs.contains(&base_sig) {
                    sigs.push(base_sig);
                }
            }
            sigs
        }
        _ => key_for_type_expression(ty)
            .map(|(_, sig)| vec![sig])
            .unwrap_or_default(),
    }
}

fn build_via_component_mapping(
    via: Option<&FormOrDeclaration>,
    sub_components: &[String],
) -> Vec<Option<usize>> {
    let Some(via_form) = via else {
        return (0..sub_components.len()).map(Some).collect();
    };
    let via_names = form_tuple_components(via_form);
    if via_names.is_empty() {
        return (0..sub_components.len()).map(Some).collect();
    }
    via_names
        .iter()
        .map(|name| sub_components.iter().position(|c| c == name))
        .collect()
}

// =============================================================================
// Tier 2 Validation: `. automatic:` (3 Guaranteed-Terminating Shapes) & Refines
// =============================================================================

#[allow(clippy::too_many_arguments)]
fn validate_and_register_tier2_theorem(
    heading: Option<&CommandHeader>,
    given: Option<&GivenSection>,
    where_: Option<&WhereSection>,
    then: &ThenSection,
    iff: Option<&IffSection>,
    aliases: Option<&AliasesSection>,
    properties: &PropertiesSection,
    path: &Path,
    position: Option<SourcePosition>,
    registry: &mut SignatureRegistry,
    event_log: &mut EventLog,
) {
    let has_automatic = properties
        .arguments
        .iter()
        .any(|e| matches!(e, PropertyGroupEntry::Automatic));
    if !has_automatic {
        return;
    }

    let source_theorem = heading
        .map(|h| resolved_command_signature(&shape_for_header(h), registry));

    let mut ctx = TypeContext::default();
    if let Some(aliases) = aliases {
        let expr_aliases: Vec<ExpressionAlias> = aliases
            .arguments
            .iter()
            .filter_map(|a| match a {
                AliasItem::Alias(g) => match &g.alias.argument {
                    AliasKind::Expression(e) => Some(e.clone()),
                    AliasKind::SpecOperator(_) => None,
                },
            })
            .collect();
        ctx.set_local_expression_aliases(expr_aliases);
    }

    let mut given_vars: Vec<String> = Vec::new();
    let mut param_vars: HashSet<String> = HashSet::new();
    if let Some(h) = heading {
        for hs in shapes_for_header(h) {
            for p in hs.parameters {
                param_vars.insert(p);
            }
        }
    }

    let mut premises_type_facts: Vec<TypeFact> = Vec::new();
    let mut has_non_type_premise = false;

    if let Some(given_sec) = given {
        for stmt in &given_sec.arguments {
            for s in declaration_subject_keys(stmt) {
                if !given_vars.contains(&s) {
                    given_vars.push(s);
                }
            }
            for f in facts_from_declaration_statement_in_context(stmt, &ctx) {
                premises_type_facts.push(f);
            }
            if stmt.definition.is_some() {
                has_non_type_premise = true;
            }
        }
    }
    if let Some(where_sec) = where_ {
        for clause in &where_sec.arguments {
            match lower_clause_to_prop_fact(clause, &ctx, registry) {
                Some(PropFact::Type(tf)) => premises_type_facts.push(tf),
                Some(PropFact::AllOf(parts)) => {
                    for p in parts {
                        if let PropFact::Type(tf) = p {
                            premises_type_facts.push(tf);
                        } else {
                            has_non_type_premise = true;
                        }
                    }
                }
                _ => has_non_type_premise = true,
            }
        }
    }

    // Check Shape 3: Characterization Bridge (`iff:`) first.
    if let Some(bridge) = try_extract_shape3_bridge(
        source_theorem.clone(),
        &given_vars,
        &param_vars,
        &premises_type_facts,
        has_non_type_premise,
        then,
        iff,
        &ctx,
        registry,
    ) {
        registry.stage5.auto_bridges.push(bridge);
        return;
    }

    // Shapes 1 and 2 require no `iff:`, no non-TypeFact premises, and a single
    // positive `TypeFact` conclusion in `then:`.
    if iff.is_some() || has_non_type_premise || then.arguments.len() != 1 {
        emit_error(
            event_log,
            path,
            position,
            "`. automatic:` theorems must match one of the three terminating shapes: (1) functorial closure `op(v_1, ..., v_k) is? R` from `TypeFact` premises, (2) single-subject refinement promotion `X is? R` from `TypeFact` premises on `X`, or (3) single-subject `iff:` characterization bridge between `X is? R` and an atomic predicate `P(X)`",
        );
        return;
    }

    let conclusion_clause = &then.arguments[0];
    let Some(PropFact::Type(concl_tf)) = lower_clause_to_prop_fact(conclusion_clause, &ctx, registry)
    else {
        emit_error(
            event_log,
            path,
            position,
            "`. automatic:` theorems must match one of the three terminating shapes: (1) functorial closure `op(v_1, ..., v_k) is? R`, (2) single-subject refinement promotion `X is? R`, or (3) single-subject `iff:` characterization bridge",
        );
        return;
    };

    // Check Shape 2: Conditional refinement promotion (same subject `X`).
    let concl_subject = fact_subject(&concl_tf).to_owned();
    if given_vars.contains(&concl_subject) {
        // Every premise must target `concl_subject` or a type parameter.
        let mut valid_promotion = !premises_type_facts.is_empty();
        for p in &premises_type_facts {
            let ps = fact_subject(p);
            if ps != concl_subject && !param_vars.contains(ps) {
                // Allow extra `given:` type parameters used inside the type of `concl_subject`.
                if given_vars.iter().any(|v| v == ps) {
                    param_vars.insert(ps.to_owned());
                } else {
                    valid_promotion = false;
                }
            }
        }
        if valid_promotion {
            registry.stage5.auto_promotions.push(AutoPromotionRule {
                source_theorem,
                subject_var: concl_subject,
                param_vars,
                premises: premises_type_facts,
                conclusion: concl_tf,
            });
            return;
        }
    }

    // Check Shape 1: Functorial bottom-up closure `op(v_1, ..., v_k) is? R`.
    if let Some(closure) = try_extract_shape1_closure(
        source_theorem,
        conclusion_clause,
        concl_tf,
        &given_vars,
        &param_vars,
        &premises_type_facts,
        &ctx,
        registry,
    ) {
        registry.stage5.auto_closures.push(closure);
        return;
    }

    emit_error(
        event_log,
        path,
        position,
        "`. automatic:` theorem does not match any of the three guaranteed-terminating shapes (functorial closure `op(v_1, ..., v_k) is? R`, single-subject promotion `X is? R`, or single-subject `iff:` characterization bridge)",
    );
}

#[allow(clippy::too_many_arguments)]
fn try_extract_shape3_bridge(
    source_theorem: Option<String>,
    given_vars: &[String],
    param_vars: &HashSet<String>,
    base_premises: &[TypeFact],
    has_non_type_premise: bool,
    then: &ThenSection,
    iff: Option<&IffSection>,
    ctx: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<AutoBridgeRule> {
    if has_non_type_premise {
        return None;
    }
    let (lhs_prop, rhs_prop) = if let Some(iff_sec) = iff {
        if then.arguments.len() != 1 || iff_sec.arguments.len() != 1 {
            return None;
        }
        (
            lower_clause_to_prop_fact(&then.arguments[0], ctx, registry)?,
            lower_clause_to_prop_fact(&iff_sec.arguments[0], ctx, registry)?,
        )
    } else if then.arguments.len() == 1 {
        match lower_clause_to_prop_fact(&then.arguments[0], ctx, registry)? {
            PropFact::Iff { left, right } => (*left, *right),
            _ => return None,
        }
    } else {
        return None;
    };

    let (refinement, predicate) = match (&lhs_prop, &rhs_prop) {
        (PropFact::Type(tf), pred) if is_atomic_bridge_predicate(pred) => {
            (tf.clone(), pred.clone())
        }
        (pred, PropFact::Type(tf)) if is_atomic_bridge_predicate(pred) => {
            (tf.clone(), pred.clone())
        }
        _ => return None,
    };

    let subj = fact_subject(&refinement).to_owned();
    if !given_vars.contains(&subj) {
        return None;
    }
    let mut all_params = param_vars.clone();
    for v in given_vars {
        if v != &subj {
            all_params.insert(v.clone());
        }
    }
    Some(AutoBridgeRule {
        source_theorem,
        subject_var: subj,
        param_vars: all_params,
        base_premises: base_premises.to_vec(),
        refinement,
        predicate,
    })
}

fn is_atomic_bridge_predicate(prop: &PropFact) -> bool {
    match prop {
        PropFact::Atom(_) | PropFact::Eq { .. } | PropFact::Neq { .. } | PropFact::Type(_) => true,
        PropFact::Not(inner) => matches!(
            &**inner,
            PropFact::Atom(_) | PropFact::Eq { .. } | PropFact::Neq { .. } | PropFact::Type(_)
        ),
        PropFact::AllOf(parts) => !parts.is_empty() && parts.iter().all(is_atomic_bridge_predicate),
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn try_extract_shape1_closure(
    source_theorem: Option<String>,
    conclusion_clause: &Clause,
    result_fact: TypeFact,
    given_vars: &[String],
    param_vars: &HashSet<String>,
    premises: &[TypeFact],
    ctx: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<AutoClosureRule> {
    let subj_expr = extract_subject_expr_from_type_clause(conclusion_clause, ctx)?;
    let (head, arg_exprs) = decompose_closure_expr(&subj_expr, ctx, premises, registry)?;
    if arg_exprs.is_empty() {
        return None;
    }

    let mut arg_patterns = Vec::with_capacity(arg_exprs.len());
    let mut used_vars = HashSet::new();
    for arg in arg_exprs {
        let e = unwrap_expr(&arg);
        match &e.kind {
            ExpressionKind::Name(n) if given_vars.contains(n) => {
                if !used_vars.insert(n.clone()) {
                    // Repeated variable (e.g., `x * x` or `f(x, x)`) is still terminating!
                }
                arg_patterns.push(ClosureArgPattern::Var(n.clone()));
            }
            _ => {
                // Must be a ground constant (does not mention any `given:` variable).
                let key = canonical_expression_key(e);
                if given_vars.iter().any(|v| key_mentions_var(&key, v)) {
                    return None;
                }
                arg_patterns.push(ClosureArgPattern::Constant(key));
            }
        }
    }
    if used_vars.is_empty() {
        return None;
    }

    let mut all_params = param_vars.clone();
    for v in given_vars {
        if !used_vars.contains(v) {
            all_params.insert(v.clone());
        }
    }

    Some(AutoClosureRule {
        source_theorem,
        head,
        arg_patterns,
        param_vars: all_params,
        arg_requirements: premises.to_vec(),
        result_fact,
    })
}

fn extract_subject_expr_from_type_clause(
    clause: &Clause,
    ctx: &TypeContext,
) -> Option<Expression> {
    let Clause::Expression(expr) = clause else {
        return None;
    };
    let expanded = if !ctx.local_expression_aliases.is_empty() {
        let (e, _) = expand_local_aliases_in_expression(expr, ctx);
        e
    } else {
        expr.clone()
    };
    match &unwrap_expr(&expanded).kind {
        ExpressionKind::IsPredicate { subjects, .. } if subjects.len() == 1 => {
            Some(subjects[0].clone())
        }
        ExpressionKind::IsType { subject, .. } => Some((**subject).clone()),
        ExpressionKind::InfixSpecStatement { subjects, .. } if subjects.len() == 1 => {
            Some(subjects[0].clone())
        }
        ExpressionKind::SpecPredicate { subjects, .. } if subjects.len() == 1 => {
            Some(subjects[0].clone())
        }
        _ => None,
    }
}

fn decompose_closure_expr(
    expr: &Expression,
    ctx: &TypeContext,
    premises: &[TypeFact],
    registry: &SignatureRegistry,
) -> Option<(ClosureOpHead, Vec<Expression>)> {
    let expanded = if !ctx.local_expression_aliases.is_empty() {
        let (e, _) = expand_local_aliases_in_expression(expr, ctx);
        e
    } else {
        expr.clone()
    };
    let e = unwrap_expr(&expanded);
    match &e.kind {
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => {
            let op_sym = binary_operator_symbol(operator);
            let mut tmp_ctx = ctx.clone();
            for f in premises {
                tmp_ctx.add_direct_fact_only(f.clone());
            }
            let target = resolve_binary_op_key_in_context(&op_sym, left, right, &tmp_ctx, registry);
            Some((
                ClosureOpHead::Binary(target),
                vec![(**left).clone(), (**right).clone()],
            ))
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            let shape = shape_for_infix_command(command);
            let sig = resolved_command_signature(&shape, registry);
            if infix_command_arguments(command).is_empty() {
                Some((
                    ClosureOpHead::Binary(BinaryTargetKey::Command(sig)),
                    vec![(**left).clone(), (**right).clone()],
                ))
            } else {
                None
            }
        }
        ExpressionKind::Prefix {
            operator,
            expression,
        } => Some((
            ClosureOpHead::UnaryPrefix(euf::unary_operator_symbol(operator)),
            vec![(**expression).clone()],
        )),
        ExpressionKind::Postfix {
            expression,
            operator,
        } => Some((
            ClosureOpHead::UnaryPostfix(operator.text.clone()),
            vec![(**expression).clone()],
        )),
        ExpressionKind::Command(cmd) => {
            let shape = shape_for_command_expression(cmd);
            let sig = resolved_command_signature(&shape, registry);
            let args: Vec<Expression> = command_expression_arguments(cmd)
                .into_iter()
                .cloned()
                .collect();
            if args.len() == 2 {
                Some((ClosureOpHead::Binary(BinaryTargetKey::Command(sig)), args))
            } else if !args.is_empty() {
                Some((ClosureOpHead::Command(sig), args))
            } else {
                None
            }
        }
        ExpressionKind::FunctionCall { name, arguments } if !arguments.is_empty() => {
            if arguments.len() == 2 {
                Some((
                    ClosureOpHead::Binary(BinaryTargetKey::Function(name.clone())),
                    arguments.clone(),
                ))
            } else {
                Some((ClosureOpHead::Function(name.clone()), arguments.clone()))
            }
        }
        _ => None,
    }
}

/// Automatically extracts a bidirectional characterization bridge from a `Refines:`
/// item whose `satisfies:`/`specifies:` has atomic predicates on the refined subject.
fn extract_refines_bridge(
    group: &RefinesGroup,
    registry: &SignatureRegistry,
) -> Option<RefinesBridgeRule> {
    if !matches!(group.heading, CommandHeader::Refined(_)) {
        return None;
    }
    let refines_sig = resolved_command_signature(&shape_for_header(&group.heading), registry);
    let header_shape = shapes_for_header(&group.heading).into_iter().next()?;
    let (base_ty, base_sig) = refined_header_base_type_fact_parts(&header_shape)?;

    let mut ctx = TypeContext::default();
    if let Some(aliases) = &group.aliases {
        let expr_aliases: Vec<ExpressionAlias> = aliases
            .arguments
            .iter()
            .filter_map(|a| match a {
                AliasItem::Alias(g) => match &g.alias.argument {
                    AliasKind::Expression(e) => Some(e.clone()),
                    AliasKind::SpecOperator(_) => None,
                },
            })
            .collect();
        ctx.set_local_expression_aliases(expr_aliases);
    }

    let subject_var = primary_subject_key(&group.refines.argument.subject);
    if subject_var.is_empty() {
        return None;
    }
    let base_fact = TypeFact::Is {
        subject: subject_var.clone(),
        ty: base_ty.clone(),
        signature: base_sig.clone(),
    };
    let param_vars: HashSet<String> = header_shape.parameters.into_iter().collect();

    let refined_fact = TypeFact::RefinedIs {
        subject: subject_var.clone(),
        ty: header_shape.type_key.clone(),
        signature: refines_sig.clone(),
        base_ty,
        base_signature: base_sig,
    };

    let mut defining_props: Vec<PropFact> = Vec::new();
    let mut all_atomic = true;

    if let Some(spec) = &group.specifies {
        for f in facts_from_declaration_statement_in_context(&spec.argument, &ctx) {
            if fact_subject(&f) == subject_var {
                defining_props.push(PropFact::Type(f));
            } else {
                all_atomic = false;
            }
        }
    }

    if let Some(sat) = &group.satisfies {
        for clause in &sat.arguments {
            match lower_clause_to_prop_fact(clause, &ctx, registry) {
                Some(prop) if is_atomic_bridge_predicate(&prop) => {
                    flatten_prop_all_of(prop, &mut defining_props);
                }
                _ => {
                    all_atomic = false;
                }
            }
        }
    }

    if defining_props.is_empty() {
        return None;
    }

    Some(RefinesBridgeRule {
        refines_signature: refines_sig,
        subject_var,
        param_vars,
        base_fact,
        refined_fact,
        defining_props,
        can_fold: all_atomic,
    })
}

fn flatten_prop_all_of(prop: PropFact, out: &mut Vec<PropFact>) {
    match prop {
        PropFact::AllOf(parts) => {
            for p in parts {
                flatten_prop_all_of(p, out);
            }
        }
        other => {
            if !out.contains(&other) {
                out.push(other);
            }
        }
    }
}

fn key_mentions_var(key: &str, var: &str) -> bool {
    if key == var {
        return true;
    }
    let bytes = key.as_bytes();
    let vbytes = var.as_bytes();
    if vbytes.is_empty() || vbytes.len() > bytes.len() {
        return false;
    }
    let mut i = 0;
    while i + vbytes.len() <= bytes.len() {
        if &bytes[i..i + vbytes.len()] == vbytes {
            let left_ok = i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric()
                    || bytes[i - 1] == b'_'
                    || bytes[i - 1] == b'\\');
            let right_ok = i + vbytes.len() == bytes.len()
                || !(bytes[i + vbytes.len()].is_ascii_alphanumeric()
                    || bytes[i + vbytes.len()] == b'_');
            if left_ok && right_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

// =============================================================================
// Runtime Active-Property Resolution (After Aliases, Disambiguates, Capabilities)
// =============================================================================

/// Resolves a binary operator expression `left op right` to its canonical
/// `BinaryTargetKey` in the current `TypeContext` (checking local aliases,
/// `Disambiguates:`, and `Enables:`/`Requires:` capabilities).
pub(super) fn resolve_binary_op_key_in_context(
    op_sym: &str,
    left: &Expression,
    right: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> BinaryTargetKey {
    // 1. Check item-local expression aliases (`alias: x + y :=> x \.real.+./ y`).
    let synthetic_op = match op_sym {
        "+" => BinaryOperator::Add(Operator::new(Span::new(0, 0), "+")),
        "-" => BinaryOperator::Subtract(Operator::new(Span::new(0, 0), "-")),
        "*" => BinaryOperator::Multiply(Operator::new(Span::new(0, 0), "*")),
        "/" => BinaryOperator::Divide(Operator::new(Span::new(0, 0), "/")),
        "^" => BinaryOperator::Power(Operator::new(Span::new(0, 0), "^")),
        "=" => BinaryOperator::Equality(Operator::new(Span::new(0, 0), "=")),
        other => BinaryOperator::Special(Operator::new(Span::new(0, 0), other)),
    };
    let synthetic_bin = Expression::new(
        Span::new(0, 0),
        ExpressionKind::Binary {
            left: Box::new(left.clone()),
            operator: synthetic_op,
            right: Box::new(right.clone()),
        },
    );
    if !context.local_expression_aliases.is_empty() {
        let (expanded, _) = expand_local_aliases_in_expression(&synthetic_bin, context);
        if expanded != synthetic_bin
            && let Some(k) = binary_target_from_expr(&expanded, registry)
        {
            return k;
        }
    }

    // 2. If `op_sym` is bound as a destructured structure component in `context`
    // (e.g. `*` in `G ::= (X, *, e)`), keep `Operator(op_sym)` so structure lookup finds it!
    if is_local_structure_component_op(op_sym, context) {
        return BinaryTargetKey::Operator(op_sym.to_owned());
    }

    // 3. Check global `Disambiguates:` branches matching operand types in `context`.
    let disamb_key = DisambiguationKey::BinaryOperator(op_sym.to_owned());
    let l_key = effective_key_for_expression(left, context, registry);
    let r_key = effective_key_for_expression(right, context, registry);
    for rule in &registry.disambiguations {
        if rule.key != disamb_key {
            continue;
        }
        let mut subst = HashMap::new();
        if let Some(p0) = rule.parameters.first() {
            subst.insert(p0.clone(), l_key.clone());
        }
        if let Some(p1) = rule.parameters.get(1) {
            subst.insert(p1.clone(), r_key.clone());
        }
        for branch in &rule.branches {
            let matches = branch.requirements.iter().all(|req| {
                let inst = substitute_fact(req, &subst);
                context.has_direct_or_subtype_fact(&inst, registry)
            });
            if matches
                && let Some(k) = binary_target_from_expr(&branch.to, registry)
            {
                return k;
            }
        }
        if let Some(else_expr) = &rule.else_expression
            && let Some(k) = binary_target_from_expr(else_expr, registry)
        {
            return k;
        }
    }

    // 4. Check `Enables:` / `Requires:` provided symbol capabilities on operand types.
    for rule in &registry.provided_symbols {
        if rule.key != disamb_key {
            continue;
        }
        let l_matches = context.subject_has_type_signature(&l_key, &rule.owner_signature, registry);
        let r_matches = context.subject_has_type_signature(&r_key, &rule.owner_signature, registry);
        if (l_matches || r_matches)
            && let Some(k) = binary_target_from_expr(&rule.target, registry)
        {
            return k;
        }
    }

    BinaryTargetKey::Operator(op_sym.to_owned())
}

fn resolve_binary_op_key_from_keys(
    op_sym: &str,
    l_key: &str,
    r_key: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> BinaryTargetKey {
    let l_expr = crate::frontend::formulation::parse_expression(l_key)
        .unwrap_or_else(|_| Expression::new(Span::new(0, 0), ExpressionKind::Name(l_key.to_owned())));
    let r_expr = crate::frontend::formulation::parse_expression(r_key)
        .unwrap_or_else(|_| Expression::new(Span::new(0, 0), ExpressionKind::Name(r_key.to_owned())));
    resolve_binary_op_key_in_context(op_sym, &l_expr, &r_expr, context, registry)
}

fn is_local_structure_component_op(op_sym: &str, context: &TypeContext) -> bool {
    let stropped = format!("`{op_sym}`");
    context
        .destructured_components_map()
        .values()
        .any(|comps| comps.iter().any(|c| c == op_sym || c == &stropped))
}

/// Computes the combined active Tier 1 properties for a `BinaryTargetKey` in
/// `context`, honoring the self-bootstrapping guard (`context.current_item_signature`).
pub(super) fn active_properties_for_target(
    target: &BinaryTargetKey,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> ActiveBinaryProps {
    let mut props = ActiveBinaryProps::default();
    let current_sig = context.current_item_signature.as_deref();

    // 1. Direct global properties matching `target` via O(1) index lookup.
    if let Some(indices) = registry.stage5.global_tier1_by_target.get(target) {
        for &idx in indices {
            let reg = &registry.stage5.tier1_properties[idx];
            if is_self_bootstrapped(reg, current_sig) {
                continue;
            }
            apply_tier1_kind_to_active(&reg.kind, None, &mut props);
        }
    }

    // 2. Structure & refinement component properties for destructured structures
    // active in `context` (e.g. `G ::= (X, *, e) is \group` + `G is? \(abelian)::group`).
    if !registry.stage5.has_structure_tier1 || context.destructured_components_map().is_empty() {
        return props;
    }

    for (owner_name, comps) in context.destructured_components_map() {
        let mut type_sigs = Vec::new();
        for fact in context.facts_slice() {
            if fact_subject(fact) != owner_name
                && !context.euf.are_equal_keys(fact_subject(fact), owner_name)
            {
                continue;
            }
            match fact {
                TypeFact::Is { signature, .. } => {
                    if !type_sigs.contains(signature) {
                        type_sigs.push(signature.clone());
                    }
                }
                TypeFact::RefinedIs {
                    signature,
                    base_signature,
                    ..
                } => {
                    if !type_sigs.contains(signature) {
                        type_sigs.push(signature.clone());
                    }
                    if !type_sigs.contains(base_signature) {
                        type_sigs.push(base_signature.clone());
                    }
                }
                _ => {}
            }
        }
        // Expand supertypes transitively.
        let expanded_sigs = expand_supertype_signatures(&type_sigs, registry);
        for type_sig in &expanded_sigs {
            let Some(indices) = registry.stage5.struct_tier1_by_type.get(type_sig) else {
                continue;
            };
            for &idx in indices {
                let reg = &registry.stage5.tier1_properties[idx];
                if is_self_bootstrapped(reg, current_sig) {
                    continue;
                }
                let PropertyOwnerKey::StructureComponent {
                    component_index,
                    pattern_key,
                    ..
                } = &reg.owner
                else {
                    continue;
                };
                let matches_target = if let Some(idx) = component_index {
                    comps.get(*idx).is_some_and(|c| component_matches_target(c, target))
                } else {
                    pattern_key == target
                };
                if matches_target {
                    apply_tier1_kind_to_active(&reg.kind, Some(comps.as_slice()), &mut props);
                }
            }
        }
    }

    props
}

fn is_self_bootstrapped(reg: &RegisteredTier1Property, current_sig: Option<&str>) -> bool {
    let Some(cur) = current_sig else {
        return false;
    };
    reg.justifying_theorems.iter().any(|s| s == cur)
}

fn component_matches_target(comp_name: &str, target: &BinaryTargetKey) -> bool {
    match target {
        BinaryTargetKey::Operator(op) => {
            comp_name == op || comp_name == format!("`{op}`")
        }
        BinaryTargetKey::Function(f) => comp_name == f,
        _ => false,
    }
}

fn apply_tier1_kind_to_active(
    kind: &RegisteredTier1Kind,
    comps: Option<&[String]>,
    props: &mut ActiveBinaryProps,
) {
    match kind {
        RegisteredTier1Kind::Unary(u) => match u {
            UnaryPropertyKind::Reflexive => props.reflexive = true,
            UnaryPropertyKind::Irreflexive => props.irreflexive = true,
            UnaryPropertyKind::Symmetric => props.symmetric = true,
            UnaryPropertyKind::Asymmetric => {
                props.asymmetric = true;
                props.irreflexive = true;
            }
            UnaryPropertyKind::Antisymmetric => props.antisymmetric = true,
            UnaryPropertyKind::Transitive => props.transitive = true,
            UnaryPropertyKind::Total => props.total = true,
            UnaryPropertyKind::Commutative => props.commutative = true,
            UnaryPropertyKind::Associative => props.associative = true,
            UnaryPropertyKind::Idempotent => props.idempotent = true,
        },
        RegisteredTier1Kind::ConverseOf(other) => {
            props.converse_of = Some(other.clone());
        }
        RegisteredTier1Kind::StrictOf(ns) => {
            props.strict_of = Some(ns.clone());
        }
        RegisteredTier1Kind::Identity(spec) => {
            let key = match spec {
                IdentitySpec::ExprKey(k) => k.clone(),
                IdentitySpec::Component {
                    index,
                    fallback_key,
                } => comps
                    .and_then(|c| c.get(*index))
                    .cloned()
                    .unwrap_or_else(|| fallback_key.clone()),
            };
            props.identity_key = Some(key);
        }
    }
}

fn expand_supertype_signatures(
    initial: &[String],
    registry: &SignatureRegistry,
) -> Vec<String> {
    let mut visited = Vec::new();
    let mut queue: VecDeque<String> = initial.iter().cloned().collect();
    while let Some(sig) = queue.pop_front() {
        if visited.contains(&sig) {
            continue;
        }
        visited.push(sig.clone());
        for ext in &registry.extension_rules {
            if ext.subtype_signature == sig {
                if let TypeFact::Is {
                    signature: parent, ..
                } = &ext.target
                {
                    if !visited.contains(parent) {
                        queue.push_back(parent.clone());
                    }
                }
            }
        }
        for rext in &registry.refinement_extension_rules {
            if rext.subtype_signature == sig {
                if let RefinementExtensionTarget::Fact(TypeFact::RefinedIs {
                    signature: parent,
                    base_signature,
                    ..
                }) = &rext.target
                {
                    if !visited.contains(parent) {
                        queue.push_back(parent.clone());
                    }
                    if !visited.contains(base_signature) {
                        queue.push_back(base_signature.clone());
                    }
                }
            }
        }
    }
    visited
}

// =============================================================================
// Tier 1 Algebraic EUF Normalization (Commutative + Associative + Identity + Idempotent)
// =============================================================================

/// Normalizes an expression key modulo EUF congruence and all active Tier 1
/// algebraic properties (`associative`, `commutative`, `identity`, `idempotent`).
pub(super) fn algebraic_normalize_key(
    key: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> String {
    let trimmed = key.trim();
    let canon_rep = context
        .euf
        .canonical_representative_key(trimmed)
        .unwrap_or_else(|| trimmed.to_owned());
    let Ok(expr) = crate::frontend::formulation::parse_expression(&canon_rep) else {
        return canon_rep;
    };
    algebraic_normalize_expr(&expr, context, registry, 0)
}

fn algebraic_normalize_expr(
    expr: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
    depth: usize,
) -> String {
    if depth > 24 {
        return canonical_expression_key(unwrap_expr(expr));
    }
    let e = unwrap_expr(expr);

    // First expand local aliases so `a + b` and `a \.real.+./ b` normalize identically.
    if !context.local_expression_aliases.is_empty() {
        let (expanded, _) = expand_local_aliases_in_expression(e, context);
        if expanded != *e {
            let mut child = context.clone();
            child.clear_local_expression_aliases();
            return algebraic_normalize_expr(&expanded, &child, registry, depth + 1);
        }
    }

    match &e.kind {
        ExpressionKind::Name(n) | ExpressionKind::InferredName(n) => context
            .euf
            .canonical_representative_key(n)
            .unwrap_or_else(|| n.clone()),
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => {
            let op_sym = binary_operator_symbol(operator);
            let target = resolve_binary_op_key_in_context(&op_sym, left, right, context, registry);
            let props = active_properties_for_target(&target, context, registry);
            if props.has_algebraic_props() {
                return normalize_algebraic_binary_app(
                    &target,
                    left,
                    right,
                    &props,
                    context,
                    registry,
                    depth + 1,
                );
            }
            let l = algebraic_normalize_expr(left, context, registry, depth + 1);
            let r = algebraic_normalize_expr(right, context, registry, depth + 1);
            let raw = format!("({l} {op_sym} {r})");
            context
                .euf
                .canonical_representative_key(&raw)
                .unwrap_or(raw)
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            let shape = shape_for_infix_command(command);
            let sig = resolved_command_signature(&shape, registry);
            if infix_command_arguments(command).is_empty() {
                let target = BinaryTargetKey::Command(sig.clone());
                let props = active_properties_for_target(&target, context, registry);
                if props.has_algebraic_props() {
                    return normalize_algebraic_binary_app(
                        &target,
                        left,
                        right,
                        &props,
                        context,
                        registry,
                        depth + 1,
                    );
                }
            }
            let l = algebraic_normalize_expr(left, context, registry, depth + 1);
            let r = algebraic_normalize_expr(right, context, registry, depth + 1);
            let raw = format!("$infix({sig}; {l}, {r})");
            context
                .euf
                .canonical_representative_key(&raw)
                .unwrap_or(raw)
        }
        ExpressionKind::Command(cmd) => {
            let args = command_expression_arguments(cmd);
            let shape = shape_for_command_expression(cmd);
            let sig = resolved_command_signature(&shape, registry);
            if args.len() == 2 && cmd.context.is_none() {
                let target = BinaryTargetKey::Command(sig.clone());
                let props = active_properties_for_target(&target, context, registry);
                if props.has_algebraic_props() {
                    return normalize_algebraic_binary_app(
                        &target,
                        args[0],
                        args[1],
                        &props,
                        context,
                        registry,
                        depth + 1,
                    );
                }
            }
            if args.is_empty() {
                return context
                    .euf
                    .canonical_representative_key(&sig)
                    .unwrap_or(sig);
            }
            let norm_args: Vec<String> = args
                .into_iter()
                .map(|a| algebraic_normalize_expr(a, context, registry, depth + 1))
                .collect();
            let raw = format!("$cmd({sig}; {})", norm_args.join(", "));
            context
                .euf
                .canonical_representative_key(&raw)
                .unwrap_or(raw)
        }
        ExpressionKind::FunctionCall { name, arguments } => {
            if arguments.len() == 2 {
                let target = BinaryTargetKey::Function(name.clone());
                let props = active_properties_for_target(&target, context, registry);
                if props.has_algebraic_props() {
                    return normalize_algebraic_binary_app(
                        &target,
                        &arguments[0],
                        &arguments[1],
                        &props,
                        context,
                        registry,
                        depth + 1,
                    );
                }
            }
            let fn_rep = context
                .euf
                .canonical_representative_key(name)
                .unwrap_or_else(|| name.clone());
            let norm_args: Vec<String> = arguments
                .iter()
                .map(|a| algebraic_normalize_expr(a, context, registry, depth + 1))
                .collect();
            let raw = format!("{fn_rep}({})", norm_args.join(", "));
            context
                .euf
                .canonical_representative_key(&raw)
                .unwrap_or(raw)
        }
        ExpressionKind::Prefix {
            operator,
            expression,
        } => {
            let inner = algebraic_normalize_expr(expression, context, registry, depth + 1);
            format!("({}{inner})", euf::unary_operator_symbol(operator))
        }
        ExpressionKind::Postfix {
            expression,
            operator,
        } => {
            let inner = algebraic_normalize_expr(expression, context, registry, depth + 1);
            format!("({inner}{})", operator.text)
        }
        ExpressionKind::MemberAccess { owner, name } => {
            let o = algebraic_normalize_expr(owner, context, registry, depth + 1);
            format!("{o}.{name}")
        }
        ExpressionKind::MemberCall {
            owner,
            name,
            arguments,
        } => {
            let o = algebraic_normalize_expr(owner, context, registry, depth + 1);
            let norm_args: Vec<String> = arguments
                .iter()
                .map(|a| algebraic_normalize_expr(a, context, registry, depth + 1))
                .collect();
            format!("{o}.{name}({})", norm_args.join(", "))
        }
        _ => {
            let k = canonical_expression_key(e);
            context
                .euf
                .canonical_representative_key(&k)
                .unwrap_or(k)
        }
    }
}

fn normalize_algebraic_binary_app(
    target: &BinaryTargetKey,
    left: &Expression,
    right: &Expression,
    props: &ActiveBinaryProps,
    context: &TypeContext,
    registry: &SignatureRegistry,
    depth: usize,
) -> String {
    // 1. Collect operands, flattening nested occurrences of `target` if `associative`.
    let mut flat_args = Vec::new();
    collect_assoc_operands(
        left,
        target,
        props.associative,
        context,
        registry,
        depth,
        &mut flat_args,
    );
    collect_assoc_operands(
        right,
        target,
        props.associative,
        context,
        registry,
        depth,
        &mut flat_args,
    );

    // 2. Eliminate identity operands (modulo EUF).
    if let Some(id_key) = &props.identity_key {
        let norm_id = context
            .euf
            .canonical_representative_key(id_key)
            .unwrap_or_else(|| id_key.clone());
        flat_args.retain(|arg| {
            arg != &norm_id
                && arg != id_key
                && !context.euf.are_equal_keys(arg, id_key)
                && !context.euf.are_equal_keys(arg, &norm_id)
        });
        if flat_args.is_empty() {
            return norm_id;
        }
    }

    // 3. Commutative canonical sorting.
    if props.commutative {
        flat_args.sort();
    }

    // 4. Idempotent deduplication.
    if props.idempotent {
        flat_args.dedup();
    }

    if flat_args.len() == 1 {
        return flat_args.remove(0);
    }

    let op_tag = format_target_key(target);
    format!("$ac({op_tag}; {})", flat_args.join(", "))
}

fn collect_assoc_operands(
    expr: &Expression,
    target: &BinaryTargetKey,
    associative: bool,
    context: &TypeContext,
    registry: &SignatureRegistry,
    depth: usize,
    out: &mut Vec<String>,
) {
    if associative && depth <= 24 {
        let e = unwrap_expr(expr);
        // Check local aliases before matching nested associative calls.
        if !context.local_expression_aliases.is_empty() {
            let (expanded, _) = expand_local_aliases_in_expression(e, context);
            if expanded != *e {
                let mut child = context.clone();
                child.clear_local_expression_aliases();
                collect_assoc_operands(
                    &expanded,
                    target,
                    associative,
                    &child,
                    registry,
                    depth + 1,
                    out,
                );
                return;
            }
        }
        match &e.kind {
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let op_sym = binary_operator_symbol(operator);
                let resolved =
                    resolve_binary_op_key_in_context(&op_sym, left, right, context, registry);
                if &resolved == target {
                    collect_assoc_operands(left, target, true, context, registry, depth + 1, out);
                    collect_assoc_operands(right, target, true, context, registry, depth + 1, out);
                    return;
                }
            }
            ExpressionKind::InfixCommand {
                left,
                command,
                right,
            } if infix_command_arguments(command).is_empty() => {
                let sig = resolved_command_signature(&shape_for_infix_command(command), registry);
                if target == &BinaryTargetKey::Command(sig) {
                    collect_assoc_operands(left, target, true, context, registry, depth + 1, out);
                    collect_assoc_operands(right, target, true, context, registry, depth + 1, out);
                    return;
                }
            }
            ExpressionKind::Command(cmd)
                if cmd.context.is_none() && command_expression_arguments(cmd).len() == 2 =>
            {
                let sig = resolved_command_signature(&shape_for_command_expression(cmd), registry);
                if target == &BinaryTargetKey::Command(sig) {
                    let args = command_expression_arguments(cmd);
                    collect_assoc_operands(args[0], target, true, context, registry, depth + 1, out);
                    collect_assoc_operands(args[1], target, true, context, registry, depth + 1, out);
                    return;
                }
            }
            ExpressionKind::FunctionCall { name, arguments }
                if arguments.len() == 2 && target == &BinaryTargetKey::Function(name.clone()) =>
            {
                collect_assoc_operands(
                    &arguments[0],
                    target,
                    true,
                    context,
                    registry,
                    depth + 1,
                    out,
                );
                collect_assoc_operands(
                    &arguments[1],
                    target,
                    true,
                    context,
                    registry,
                    depth + 1,
                    out,
                );
                return;
            }
            _ => {}
        }
    }
    out.push(algebraic_normalize_expr(expr, context, registry, depth + 1));
}

/// Checks equality between two expression keys modulo EUF + Tier 1 algebraic
/// properties (`commutative`, `associative`, `identity`, `idempotent`).
pub(super) fn are_equal_keys_stage5(
    left: &str,
    right: &str,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    if left == right || context.euf.are_equal_keys(left, right) {
        return true;
    }
    if !registry.stage5.has_algebraic_tier1 {
        return false;
    }
    let nl = algebraic_normalize_key(left, context, registry);
    let nr = algebraic_normalize_key(right, context, registry);
    nl == nr || context.euf.are_equal_keys(&nl, &nr)
}

/// Merges algebraic normal forms of every interned key in `context.euf` so
/// transitive chains such as `x = a + b`, `b + a = y` => `x = y` collapse in EUF.
fn saturate_algebraic_euf(context: &mut TypeContext, registry: &SignatureRegistry) -> bool {
    if !registry.stage5.has_algebraic_tier1 {
        return false;
    }
    let keys: Vec<String> = context.euf.all_keys();
    let mut changed = false;
    for key in keys {
        let norm = algebraic_normalize_key(&key, context, registry);
        if norm != key && !context.euf.are_equal_keys(&key, &norm) {
            if context.euf.merge_keys(&key, &norm) {
                changed = true;
            }
        }
    }
    changed
}

// =============================================================================
// Tier 1 Relation Engine
// =============================================================================

/// Extracts `(BinaryTargetKey, left_key, right_key)` from a relational `PropFact`.
fn extract_binary_relation_from_prop(
    prop: &PropFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<(BinaryTargetKey, String, String)> {
    match prop {
        PropFact::Atom(AtomFact::Binary {
            operator,
            left,
            right,
        }) => {
            let key = resolve_binary_op_key_from_keys(operator, left, right, context, registry);
            Some((key, left.clone(), right.clone()))
        }
        PropFact::Atom(AtomFact::InfixCommand { signature, args }) if args.len() == 2 => {
            Some((
                BinaryTargetKey::Command(signature.clone()),
                args[0].clone(),
                args[1].clone(),
            ))
        }
        PropFact::Atom(AtomFact::Command { signature, args }) if args.len() == 2 => Some((
            BinaryTargetKey::Command(signature.clone()),
            args[0].clone(),
            args[1].clone(),
        )),
        PropFact::Type(TypeFact::InfixSpec {
            subject,
            signature,
            args,
            target,
        }) if args.is_empty() => Some((
            BinaryTargetKey::Command(signature.clone()),
            subject.clone(),
            target.clone(),
        )),
        PropFact::Type(TypeFact::Spec {
            subject,
            operator,
            target,
        }) => Some((
            BinaryTargetKey::QuotedSpec(operator.clone()),
            subject.clone(),
            target.clone(),
        )),
        _ => None,
    }
}

/// Canonicalizes a relation edge `(rel, a, b)` through `converseOf:` so mirrored
/// relations (`>` and `<`, `⊇` and `⊆`) map to one canonical relation.
fn canonicalize_relation_edge(
    rel: &BinaryTargetKey,
    left: String,
    right: String,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> (BinaryTargetKey, String, String) {
    let props = active_properties_for_target(rel, context, registry);
    if let Some(target_rel) = props.converse_of {
        // Break symmetric `A converseOf B` / `B converseOf A` ties deterministically.
        let target_props = active_properties_for_target(&target_rel, context, registry);
        let flip = if target_props.converse_of.as_ref() == Some(rel) {
            format_target_key(&target_rel) < format_target_key(rel)
        } else {
            true
        };
        if flip {
            return (target_rel, right, left);
        }
    }
    (rel.clone(), left, right)
}

/// Finds a strict relation `R` with `strictOf: non_strict`, if any exists.
fn find_strict_partner(
    non_strict: &BinaryTargetKey,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<BinaryTargetKey> {
    let indices = registry
        .stage5
        .strict_partner_by_non_strict
        .get(non_strict)?;
    let current_sig = context.current_item_signature.as_deref();
    for &idx in indices {
        let reg = &registry.stage5.tier1_properties[idx];
        if is_self_bootstrapped(reg, current_sig) {
            continue;
        }
        match &reg.owner {
            PropertyOwnerKey::Global(k) => return Some(k.clone()),
            PropertyOwnerKey::StructureComponent { pattern_key, .. } => {
                return Some(pattern_key.clone());
            }
        }
    }
    None
}

/// Builds a directed relation graph from `context.prop_facts` and runs bounded
/// Tier 1 relation closure (converse, strictOf weakening/strengthening, total
/// negation flipping, irreflexive/asymmetric !=, antisymmetric EUF collapse).
fn saturate_tier1_relations(context: &mut TypeContext, registry: &SignatureRegistry) -> bool {
    if !registry.stage5.has_relation_tier1 || context.prop_facts.facts().is_empty() {
        return false;
    }

    let mut changed = false;

    for _round in 0..8 {
        let mut new_props: Vec<PropFact> = Vec::new();
        let mut new_eqs: Vec<(String, String)> = Vec::new();

        // Collect all canonical positive and negative binary relation edges.
        let mut pos_edges: Vec<(BinaryTargetKey, String, String)> = Vec::new();
        let mut neg_edges: Vec<(BinaryTargetKey, String, String)> = Vec::new();

        for fact in context.prop_facts.facts() {
            if let Some((rel, l, r)) = extract_binary_relation_from_prop(fact, context, registry) {
                let canon = canonicalize_relation_edge(&rel, l, r, context, registry);
                if !pos_edges.contains(&canon) {
                    pos_edges.push(canon);
                }
            } else if let PropFact::Not(inner) = fact
                && let Some((rel, l, r)) =
                    extract_binary_relation_from_prop(inner, context, registry)
            {
                let canon = canonicalize_relation_edge(&rel, l, r, context, registry);
                if !neg_edges.contains(&canon) {
                    neg_edges.push(canon);
                }
            }
        }

        // 1. Positive edge consequences: irreflexive/asymmetric => !=, strictOf weakening,
        //    strictOf strengthening, symmetric reverse.
        for (rel, l, r) in &pos_edges {
            let props = active_properties_for_target(rel, context, registry);
            if props.irreflexive || props.asymmetric {
                let neq = PropFact::Neq {
                    left: l.clone(),
                    right: r.clone(),
                };
                if !context.prop_facts.contains(&neq, &context.euf) {
                    new_props.push(neq);
                }
            }
            if let Some(ns_rel) = &props.strict_of {
                // Weakening: strict(l, r) => non_strict(l, r) AND l != r.
                let ns_prop = make_prop_for_relation(ns_rel, l.clone(), r.clone());
                if !context.prop_facts.contains(&ns_prop, &context.euf) {
                    new_props.push(ns_prop);
                }
                let neq = PropFact::Neq {
                    left: l.clone(),
                    right: r.clone(),
                };
                if !context.prop_facts.contains(&neq, &context.euf) {
                    new_props.push(neq);
                }
            }
            // Strengthening: non_strict(l, r) AND l != r => strict(l, r).
            if let Some(strict_rel) = find_strict_partner(rel, context, registry) {
                let neq = PropFact::Neq {
                    left: l.clone(),
                    right: r.clone(),
                };
                if context.prop_facts.contains(&neq, &context.euf) {
                    let s_prop = make_prop_for_relation(&strict_rel, l.clone(), r.clone());
                    if !context.prop_facts.contains(&s_prop, &context.euf) {
                        new_props.push(s_prop);
                    }
                }
            }
            // Also propagate canonicalized `converseOf:` edge back into `prop_facts`
            // so downstream Tier 2 bridges (like `x > 0` vs `0 < x`) see both spellings!
            let back_converse = find_converse_partners(rel, context, registry);
            for conv_rel in back_converse {
                let conv_prop = make_prop_for_relation(&conv_rel, r.clone(), l.clone());
                if !context.prop_facts.contains(&conv_prop, &context.euf) {
                    new_props.push(conv_prop);
                }
            }
        }

        // 2. Negated edge consequences (`total:`):
        //    - not (a <= b) => b < a (with strictOf) or b <= a
        //    - not (a < b)  => b <= a (with strictOf), and if a != b => b < a
        for (rel, l, r) in &neg_edges {
            let props = active_properties_for_target(rel, context, registry);
            if !props.total {
                continue;
            }
            if let Some(strict_rel) = find_strict_partner(rel, context, registry) {
                // `rel` is non-strict total (`<=`): `not (l <= r)` => `r < l`!
                let flipped = make_prop_for_relation(&strict_rel, r.clone(), l.clone());
                if !context.prop_facts.contains(&flipped, &context.euf) {
                    new_props.push(flipped);
                }
            } else if let Some(ns_rel) = &props.strict_of {
                // `rel` is strict total (`<`): `not (l < r)` => `r <= l`!
                let flipped_ns = make_prop_for_relation(ns_rel, r.clone(), l.clone());
                if !context.prop_facts.contains(&flipped_ns, &context.euf) {
                    new_props.push(flipped_ns);
                }
                let neq = PropFact::Neq {
                    left: l.clone(),
                    right: r.clone(),
                };
                if context.prop_facts.contains(&neq, &context.euf) {
                    let flipped_s = make_prop_for_relation(rel, r.clone(), l.clone());
                    if !context.prop_facts.contains(&flipped_s, &context.euf) {
                        new_props.push(flipped_s);
                    }
                }
            } else {
                // Non-strict total without a strict partner: `not (l R r)` => `r R l`.
                let flipped = make_prop_for_relation(rel, r.clone(), l.clone());
                if !context.prop_facts.contains(&flipped, &context.euf) {
                    new_props.push(flipped);
                }
            }
        }

        // 3. Antisymmetry cycle collapse (including multi-hop transitive cycles!).
        //    Collect unique relations appearing in `pos_edges`.
        let mut rel_set: Vec<BinaryTargetKey> = Vec::new();
        for (rel, _, _) in &pos_edges {
            if !rel_set.contains(rel) {
                rel_set.push(rel.clone());
            }
        }
        for rel in &rel_set {
            let props = active_properties_for_target(rel, context, registry);
            if !props.antisymmetric {
                continue;
            }
            // Collect nodes involved in `rel`.
            let mut nodes: Vec<String> = Vec::new();
            for (erel, l, r) in &pos_edges {
                if erel == rel {
                    if !nodes.contains(l) {
                        nodes.push(l.clone());
                    }
                    if !nodes.contains(r) {
                        nodes.push(r.clone());
                    }
                }
            }
            for i in 0..nodes.len() {
                for j in (i + 1)..nodes.len() {
                    let a = &nodes[i];
                    let b = &nodes[j];
                    if are_equal_keys_stage5(a, b, context, registry) {
                        continue;
                    }
                    if relation_reaches(rel, a, b, &pos_edges, context, registry)
                        && relation_reaches(rel, b, a, &pos_edges, context, registry)
                    {
                        new_eqs.push((a.clone(), b.clone()));
                    }
                }
            }
        }

        let mut round_changed = false;
        for (a, b) in new_eqs {
            if context.euf.merge_keys(&a, &b) {
                round_changed = true;
            }
            let eq = PropFact::Eq { left: a, right: b };
            if !context.prop_facts.contains(&eq, &context.euf) {
                context.assume_prop_fact(eq);
                round_changed = true;
            }
        }
        for p in new_props {
            if !context.prop_facts.contains(&p, &context.euf) {
                context.assume_prop_fact(p);
                round_changed = true;
            }
        }
        if saturate_algebraic_euf(context, registry) {
            round_changed = true;
        }
        if round_changed {
            changed = true;
        } else {
            break;
        }
    }

    changed
}

fn find_converse_partners(
    canon_rel: &BinaryTargetKey,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<BinaryTargetKey> {
    let mut out = Vec::new();
    let Some(indices) = registry.stage5.converse_partners_by_target.get(canon_rel) else {
        return out;
    };
    let current_sig = context.current_item_signature.as_deref();
    for &idx in indices {
        let reg = &registry.stage5.tier1_properties[idx];
        if is_self_bootstrapped(reg, current_sig) {
            continue;
        }
        if let RegisteredTier1Kind::ConverseOf(target) = &reg.kind {
            let owner_key = match &reg.owner {
                PropertyOwnerKey::Global(k) => k,
                PropertyOwnerKey::StructureComponent { pattern_key, .. } => pattern_key,
            };
            if target == canon_rel && !out.contains(owner_key) {
                out.push(owner_key.clone());
            } else if owner_key == canon_rel && !out.contains(target) {
                out.push(target.clone());
            }
        }
    }
    out
}

fn make_prop_for_relation(rel: &BinaryTargetKey, left: String, right: String) -> PropFact {
    match rel {
        BinaryTargetKey::Operator(op) => PropFact::Atom(AtomFact::Binary {
            operator: op.clone(),
            left,
            right,
        }),
        BinaryTargetKey::Command(sig) => {
            if sig.starts_with("\\.") {
                PropFact::Atom(AtomFact::InfixCommand {
                    signature: sig.clone(),
                    args: vec![left, right],
                })
            } else if sig.starts_with("\\:") {
                PropFact::Type(TypeFact::InfixSpec {
                    subject: left,
                    signature: sig.clone(),
                    args: Vec::new(),
                    target: right,
                })
            } else {
                PropFact::Atom(AtomFact::Command {
                    signature: sig.clone(),
                    args: vec![left, right],
                })
            }
        }
        BinaryTargetKey::QuotedSpec(op) => PropFact::Type(TypeFact::Spec {
            subject: left,
            operator: op.clone(),
            target: right,
        }),
        BinaryTargetKey::Function(name) => {
            PropFact::Atom(AtomFact::Expr(format!("{name}({left}, {right})")))
        }
    }
}

/// Directed BFS reachability over `pos_edges` supporting `transitive:`,
/// `symmetric:`, `reflexive:`, and mixed strict/non-strict chains (`strictOf:`).
fn relation_reaches(
    goal_rel: &BinaryTargetKey,
    src: &str,
    dst: &str,
    pos_edges: &[(BinaryTargetKey, String, String)],
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    let props = active_properties_for_target(goal_rel, context, registry);

    // Reflexive shortcut (modulo EUF + Tier 1 algebraic normalization).
    if props.reflexive && are_equal_keys_stage5(src, dst, context, registry) {
        return true;
    }

    // Direct 1-step check (including `symmetric:` and `strictOf:` weakening).
    let strict_partner = find_strict_partner(goal_rel, context, registry);
    let non_strict_partner = props.strict_of.clone();

    let direct_match = |a: &str, b: &str| {
        are_equal_keys_stage5(a, src, context, registry)
            && are_equal_keys_stage5(b, dst, context, registry)
    };
    for (erel, l, r) in pos_edges {
        if erel == goal_rel {
            if direct_match(l, r) || (props.symmetric && direct_match(r, l)) {
                return true;
            }
        } else if strict_partner.as_ref() == Some(erel) && direct_match(l, r) {
            return true;
        }
    }

    // Multi-step reachability requires transitivity on `goal_rel` or its non-strict partner.
    let ns_transitive = non_strict_partner
        .as_ref()
        .is_some_and(|ns| active_properties_for_target(ns, context, registry).transitive);
    if !props.transitive && !ns_transitive {
        return false;
    }

    // For a strict relation `R` with `strictOf: S`, a path must traverse at least
    // one strict `R`-edge (`used_strict == true`); for a non-strict relation `S`,
    // any `S` or strict `R` edge suffices.
    let needs_strict = non_strict_partner.is_some();

    let mut queue: VecDeque<(String, bool)> = VecDeque::new();
    let mut visited: Vec<(String, bool)> = Vec::new();
    queue.push_back((src.to_owned(), false));
    visited.push((src.to_owned(), false));

    let mut steps = 0usize;
    while let Some((cur, used_strict)) = queue.pop_front() {
        steps += 1;
        if steps > 256 {
            break;
        }
        for (erel, l, r) in pos_edges {
            let (is_matching_edge, edge_is_strict) = if erel == goal_rel {
                (true, needs_strict)
            } else if non_strict_partner.as_ref() == Some(erel) && ns_transitive {
                (true, false)
            } else if strict_partner.as_ref() == Some(erel) {
                (true, true)
            } else {
                (false, false)
            };
            if !is_matching_edge {
                continue;
            }

            let mut next_nodes = Vec::new();
            if are_equal_keys_stage5(l, &cur, context, registry) {
                next_nodes.push(r.clone());
            }
            if props.symmetric
                && erel == goal_rel
                && are_equal_keys_stage5(r, &cur, context, registry)
            {
                next_nodes.push(l.clone());
            }

            for next in next_nodes {
                let next_strict = used_strict || edge_is_strict;
                if (!needs_strict || next_strict)
                    && are_equal_keys_stage5(&next, dst, context, registry)
                {
                    return true;
                }
                let already = visited.iter().any(|(v, us)| {
                    *us == next_strict && are_equal_keys_stage5(v, &next, context, registry)
                });
                if !already {
                    visited.push((next.clone(), next_strict));
                    queue.push_back((next, next_strict));
                }
            }
        }
    }

    false
}

fn collect_positive_relation_edges(
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Vec<(BinaryTargetKey, String, String)> {
    let mut pos_edges: Vec<(BinaryTargetKey, String, String)> = Vec::new();
    for fact in context.prop_facts.facts() {
        if let Some((rel, l, r)) = extract_binary_relation_from_prop(fact, context, registry) {
            let canon = canonicalize_relation_edge(&rel, l, r, context, registry);
            if !pos_edges.contains(&canon) {
                pos_edges.push(canon);
            }
        }
    }
    pos_edges
}

/// Checks if a single `PropFact` goal follows directly from Tier 1 relation &
/// algebraic rules on an already-saturated `context`.
fn prove_goal_tier1(
    goal: &PropFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    prove_goal_tier1_with_edges(goal, None, context, registry)
}

fn prove_goal_tier1_with_edges(
    goal: &PropFact,
    precomputed_edges: Option<&[(BinaryTargetKey, String, String)]>,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    // 1. Algebraic EUF equality (`commutative`, `associative`, `identity`, `idempotent`).
    if let PropFact::Eq { left, right } = goal {
        return are_equal_keys_stage5(left, right, context, registry);
    }

    if !registry.stage5.has_relation_tier1 {
        return false;
    }

    // 2. Non-equality `a != b`: proved if any `irreflexive` or `asymmetric`
    //    relation reaches `(a, b)` or `(b, a)`.
    if let PropFact::Neq { left, right } = goal {
        if context.prop_facts.contains(goal, &context.euf) {
            return true;
        }
        if context.prop_facts.facts().is_empty() {
            return false;
        }
        let owned_edges;
        let pos_edges = match precomputed_edges {
            Some(edges) => edges,
            None => {
                owned_edges = collect_positive_relation_edges(context, registry);
                owned_edges.as_slice()
            }
        };
        if pos_edges.is_empty() {
            return false;
        }
        let mut seen_rels: Vec<BinaryTargetKey> = Vec::new();
        for (rel, _, _) in pos_edges {
            if !seen_rels.contains(rel) {
                seen_rels.push(rel.clone());
            }
        }
        for rel in &seen_rels {
            let props = active_properties_for_target(rel, context, registry);
            if (props.irreflexive || props.asymmetric)
                && (relation_reaches(rel, left, right, pos_edges, context, registry)
                    || relation_reaches(rel, right, left, pos_edges, context, registry))
            {
                return true;
            }
        }
        return false;
    }

    // 3. Negated relational goal `not R(a, b)`:
    //    - `irreflexive` / `asymmetric` proves `not R(a, a)` (modulo EUF)
    //    - `asymmetric` proves `not R(a, b)` whenever `R(b, a)` holds!
    if let PropFact::Not(inner) = goal {
        let Some((rel, l, r)) = extract_binary_relation_from_prop(inner, context, registry) else {
            return false;
        };
        let (canon_rel, cl, cr) = canonicalize_relation_edge(&rel, l, r, context, registry);
        let props = active_properties_for_target(&canon_rel, context, registry);
        if (props.irreflexive || props.asymmetric)
            && are_equal_keys_stage5(&cl, &cr, context, registry)
        {
            return true;
        }
        if props.asymmetric && !context.prop_facts.facts().is_empty() {
            let owned_edges;
            let pos_edges = match precomputed_edges {
                Some(edges) => edges,
                None => {
                    owned_edges = collect_positive_relation_edges(context, registry);
                    owned_edges.as_slice()
                }
            };
            if relation_reaches(&canon_rel, &cr, &cl, pos_edges, context, registry) {
                return true;
            }
        }
        return false;
    }

    // 4. Positive relational goal `R(a, b)` (handles `reflexive`, `symmetric`,
    //    `transitive`, `converseOf`, `strictOf`!).
    if let Some((rel, l, r)) = extract_binary_relation_from_prop(goal, context, registry) {
        let (canon_rel, cl, cr) = canonicalize_relation_edge(&rel, l, r, context, registry);
        let props = active_properties_for_target(&canon_rel, context, registry);
        if props.reflexive && are_equal_keys_stage5(&cl, &cr, context, registry) {
            return true;
        }
        if context.prop_facts.facts().is_empty() {
            return false;
        }
        let owned_edges;
        let pos_edges = match precomputed_edges {
            Some(edges) => edges,
            None => {
                owned_edges = collect_positive_relation_edges(context, registry);
                owned_edges.as_slice()
            }
        };
        if pos_edges.is_empty() {
            return false;
        }
        if relation_reaches(&canon_rel, &cl, &cr, pos_edges, context, registry) {
            return true;
        }
        // Strengthening check: if `canon_rel` has `strictOf: S`, check `S(cl, cr)` AND `cl != cr`!
        if let Some(ns_rel) = &props.strict_of
            && relation_reaches(ns_rel, &cl, &cr, pos_edges, context, registry)
            && prove_goal_tier1_with_edges(
                &PropFact::Neq {
                    left: cl.clone(),
                    right: cr.clone(),
                },
                Some(pos_edges),
                context,
                registry,
            )
        {
            return true;
        }
    }

    false
}

// =============================================================================
// Tier 2 Automatic Enrichment Engine (Shape 1 + Shape 2 + Shape 3 + Direct Refines)
// =============================================================================

fn enrich_expr_recursive(
    expression: &Expression,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
    depth: usize,
    per_subject_dirty: &mut bool,
) -> bool {
    if depth > 24 {
        return false;
    }
    if !registry.stage5.has_algebraic_tier1 && registry.stage5.auto_closures.is_empty() {
        return false;
    }
    let expr = unwrap_expr(expression);

    // Expand local aliases so `x + y` and `x \.real.+./ y` both fire Shape 1 closures.
    if !context.local_expression_aliases.is_empty() {
        let (expanded, _) = expand_local_aliases_in_expression(expr, context);
        if expanded != *expr {
            let mut changed = false;
            let orig_key = effective_key_for_expression(expr, context, registry);
            let exp_key = effective_key_for_expression(&expanded, context, registry);
            if orig_key != exp_key && context.euf.merge_keys(&orig_key, &exp_key) {
                changed = true;
            }
            let mut child = context.clone();
            child.clear_local_expression_aliases();
            let mut child_dirty = *per_subject_dirty;
            enrich_expr_recursive(&expanded, &mut child, registry, depth + 1, &mut child_dirty);
            // Copy newly derived facts back, rebinding expanded key to orig_key as well.
            for fact in child.facts_slice() {
                if !context.facts_slice().contains(fact) {
                    context.add_direct_fact_only(fact.clone());
                    changed = true;
                    *per_subject_dirty = true;
                }
                if fact_subject(fact) == exp_key && orig_key != exp_key {
                    let rebound = rebind_fact_subject_simple(fact, &orig_key);
                    if !context.facts_slice().contains(&rebound) {
                        context.add_direct_fact_only(rebound);
                        changed = true;
                        *per_subject_dirty = true;
                    }
                }
            }
            return changed;
        }
    }

    let mut changed = false;

    // 1. Recurse bottom-up into sub-expressions first.
    match &expr.kind {
        ExpressionKind::Binary { left, right, .. } => {
            changed |= enrich_expr_recursive(left, context, registry, depth + 1, per_subject_dirty);
            changed |=
                enrich_expr_recursive(right, context, registry, depth + 1, per_subject_dirty);
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            changed |= enrich_expr_recursive(left, context, registry, depth + 1, per_subject_dirty);
            for mid in infix_command_arguments(command) {
                changed |=
                    enrich_expr_recursive(mid, context, registry, depth + 1, per_subject_dirty);
            }
            changed |=
                enrich_expr_recursive(right, context, registry, depth + 1, per_subject_dirty);
        }
        ExpressionKind::Prefix { expression, .. } | ExpressionKind::Postfix { expression, .. } => {
            changed |=
                enrich_expr_recursive(expression, context, registry, depth + 1, per_subject_dirty);
        }
        ExpressionKind::Command(cmd) => {
            for arg in command_expression_arguments(cmd) {
                changed |=
                    enrich_expr_recursive(arg, context, registry, depth + 1, per_subject_dirty);
            }
        }
        ExpressionKind::FunctionCall { arguments, .. } => {
            for arg in arguments {
                changed |=
                    enrich_expr_recursive(arg, context, registry, depth + 1, per_subject_dirty);
            }
        }
        ExpressionKind::MemberAccess { owner, .. } => {
            changed |=
                enrich_expr_recursive(owner, context, registry, depth + 1, per_subject_dirty);
        }
        ExpressionKind::MemberCall {
            owner, arguments, ..
        } => {
            changed |=
                enrich_expr_recursive(owner, context, registry, depth + 1, per_subject_dirty);
            for arg in arguments {
                changed |=
                    enrich_expr_recursive(arg, context, registry, depth + 1, per_subject_dirty);
            }
        }
        _ => {}
    }

    // 2. Register numeric literal type facts on leaf literals so `1` in `x^2 + 1` has its type.
    let expr_key = effective_key_for_expression(expr, context, registry);

    if let ExpressionKind::Name(lit) = &expr.kind
        && !context.has_symbol(lit)
        && let Some(lit_fact) = numeric_literal_fact(&expr_key, registry)
        && !context.facts_slice().contains(&lit_fact)
    {
        context.add_direct_fact_only(lit_fact);
        changed = true;
        *per_subject_dirty = true;
    }

    // Intern into EUF so algebraic normalization sees this expression.
    if registry.stage5.has_algebraic_tier1 {
        let norm = algebraic_normalize_expr(expr, context, registry, 0);
        if norm != expr_key && context.euf.merge_keys(&expr_key, &norm) {
            changed = true;
        }
    }

    if registry.stage5.auto_closures.is_empty() {
        return changed;
    }

    // 3. Decompose this expression and check indexed Shape 1 rules BEFORE running
    //    any per-subject fixpoint (leaf nodes and unrelated operators skip it completely).
    let Some((head, arg_exprs)) = decompose_closure_expr(expr, context, &[], registry) else {
        return changed;
    };
    let Some(rule_indices) = registry.stage5.auto_closures_by_head.get(&head) else {
        return changed;
    };

    let current_sig = context.current_item_signature.as_deref();
    let has_candidate = rule_indices.iter().any(|&idx| {
        let rule = &registry.stage5.auto_closures[idx];
        rule.arg_patterns.len() == arg_exprs.len()
            && !(rule.source_theorem.is_some() && rule.source_theorem.as_deref() == current_sig)
    });
    if !has_candidate {
        return changed;
    }

    // Materialize Tier 1 relation consequences and operand refinements (e.g.
    // `not (y <= 0) => y > 0 => y is? positive`) once before matching Shape 1
    // rules, skipping when nothing changed since the last saturation pass.
    if *per_subject_dirty {
        if saturate_stage5_fixpoint(context, registry) {
            changed = true;
        }
        *per_subject_dirty = false;
    }

    let arg_keys: Vec<String> = arg_exprs
        .iter()
        .map(|a| effective_key_for_expression(a, context, registry))
        .collect();

    let is_commutative = match &head {
        ClosureOpHead::Binary(bk) => {
            active_properties_for_target(bk, context, registry).commutative
        }
        _ => false,
    };

    let current_sig_owned = context.current_item_signature.clone();
    for &idx in rule_indices {
        let rule = &registry.stage5.auto_closures[idx];
        if rule.source_theorem.is_some() && rule.source_theorem == current_sig_owned {
            continue;
        }
        if rule.arg_patterns.len() != arg_keys.len() {
            continue;
        }

        let mut candidate_arg_orders = vec![arg_keys.clone()];
        if is_commutative && arg_keys.len() == 2 && arg_keys[0] != arg_keys[1] {
            candidate_arg_orders.push(vec![arg_keys[1].clone(), arg_keys[0].clone()]);
        }

        for ordered_args in candidate_arg_orders {
            let Some(mut subst) =
                match_closure_args(&rule.arg_patterns, &ordered_args, context, registry)
            else {
                continue;
            };
            if satisfy_type_fact_premises(
                &rule.arg_requirements,
                &rule.param_vars,
                &mut subst,
                context,
                registry,
            ) {
                let mut instantiated = substitute_type_fact(&rule.result_fact, &subst);
                instantiated = rebind_fact_subject_simple(&instantiated, &expr_key);
                if !context.facts_slice().contains(&instantiated) {
                    context.add_direct_fact_only(instantiated);
                    changed = true;
                    *per_subject_dirty = true;
                }
            }
        }
    }

    changed
}

fn match_closure_args(
    patterns: &[ClosureArgPattern],
    actuals: &[String],
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<HashMap<String, String>> {
    let mut subst: HashMap<String, String> = HashMap::new();
    for (pat, act) in patterns.iter().zip(actuals.iter()) {
        match pat {
            ClosureArgPattern::Var(v) => {
                if let Some(prev) = subst.get(v.as_str()) {
                    if !are_equal_keys_stage5(prev, act, context, registry) {
                        return None;
                    }
                } else {
                    subst.insert(v.clone(), act.clone());
                }
            }
            ClosureArgPattern::Constant(c) => {
                if !are_equal_keys_stage5(c, act, context, registry) {
                    return None;
                }
            }
        }
    }
    Some(subst)
}

/// Checks (and binds any extra type parameters in `param_vars`) that every
/// `TypeFact` premise holds in `context`.
fn satisfy_type_fact_premises(
    premises: &[TypeFact],
    param_vars: &HashSet<String>,
    subst: &mut HashMap<String, String>,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    for req in premises {
        let inst = substitute_type_fact(req, subst);
        if context.has_direct_or_subtype_fact(&inst, registry) {
            continue;
        }
        // Try unifying unbound `param_vars` against facts in `context`.
        let mut matched = false;
        if !param_vars.is_empty() {
            let req_prop = PropFact::Type(inst.clone());
            for known in context.facts_slice() {
                if let Some(bound) = unify_prop_facts(
                    &req_prop,
                    &PropFact::Type(known.clone()),
                    param_vars,
                    subst,
                    context,
                )
                .into_iter()
                .next()
                {
                    *subst = bound;
                    matched = true;
                    break;
                }
            }
        }
        if !matched {
            return false;
        }
    }
    true
}

/// Runs the finite, guaranteed-terminating Stage 5 fixpoint on `context`:
/// Tier 1 relation & algebraic closure + Direct `Refines:` folding/unfolding +
/// Shape 2 refinement promotions + Shape 3 derived `iff:` bridges.
/// Returns `true` if any new facts, propositions, or EUF equalities were added.
pub(super) fn saturate_stage5_fixpoint(
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    if registry.stage5.is_empty() {
        return false;
    }
    let mut changed_any = false;
    let mut already_unfolded: HashSet<(usize, String)> = HashSet::new();
    for round in 0..12 {
        let mut pre_changed = false;
        if saturate_algebraic_euf(context, registry) {
            pre_changed = true;
        }
        if saturate_tier1_relations(context, registry) {
            pre_changed = true;
        }
        if pre_changed {
            changed_any = true;
        }
        // After round 0, `saturate_per_subject_fixpoint` has already reached its
        // own fixpoint unless `alg` or `rel` changed something this round.
        if round > 0 && !pre_changed {
            break;
        }
        let subj_changed =
            saturate_per_subject_fixpoint(context, registry, &mut already_unfolded);
        if subj_changed {
            changed_any = true;
        } else {
            break;
        }
    }
    changed_any
}

fn cached_has_direct_or_subtype_fact(
    cache: &mut HashMap<TypeFact, bool>,
    fact: &TypeFact,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    if let Some(&cached) = cache.get(fact) {
        return cached;
    }
    let holds = context.has_direct_or_subtype_fact(fact, registry);
    cache.insert(fact.clone(), holds);
    holds
}

/// Per-subject fixpoint (never creates new terms -> strictly finite & fast!):
/// 1. Direct `Refines:` unfolding (`t is? \(adj)::base` => `defining_props[x := t]`)
/// 2. Direct `Refines:` folding (`t is? \base` + all `defining_props[x := t]` => `t is? \(adj)::base`)
/// 3. Shape 2 `AutoPromotionRule` (`compact + hausdorff` => `normal`)
/// 4. Shape 3 `AutoBridgeRule` (`refinement` <-> `predicate`)
fn saturate_per_subject_fixpoint(
    context: &mut TypeContext,
    registry: &SignatureRegistry,
    already_unfolded: &mut HashSet<(usize, String)>,
) -> bool {
    if registry.stage5.refines_bridges.is_empty()
        && registry.stage5.auto_promotions.is_empty()
        && registry.stage5.auto_bridges.is_empty()
    {
        return false;
    }

    let current_sig = context.current_item_signature.clone();
    let mut changed_any = false;
    let mut prove_cache: HashMap<TypeFact, bool> = HashMap::new();

    for _iter in 0..16 {
        let mut changed = false;

        // Collect all known subjects currently mentioned in `context.facts` / `prop_facts`.
        let subjects = collect_active_subjects(context);
        if subjects.is_empty() {
            break;
        }

        // Precompute positive relation edges once per iteration (invalidated on `assume_prop_fact`).
        let mut cached_pos_edges: Option<Vec<(BinaryTargetKey, String, String)>> = None;

        // A. Direct `Refines:` unfolding & folding.
        for (bridge_idx, bridge) in registry.stage5.refines_bridges.iter().enumerate() {
            // Skip self-bootstrapping while checking this `Refines:` item itself.
            if current_sig.as_deref() == Some(bridge.refines_signature.as_str()) {
                continue;
            }
            for subj in &subjects {
                if already_unfolded.contains(&(bridge_idx, subj.clone())) {
                    continue;
                }
                let mut subst = HashMap::new();
                subst.insert(bridge.subject_var.clone(), subj.clone());
                let inst_ref = substitute_type_fact(&bridge.refined_fact, &subst);
                let has_ref =
                    cached_has_direct_or_subtype_fact(&mut prove_cache, &inst_ref, context, registry);

                if has_ref {
                    // Unfold: `t is? \(adj)::base` => each defining atomic predicate.
                    for dp in &bridge.defining_props {
                        let inst_prop = substitute_prop_fact(dp, &subst);
                        if !context.prop_facts.contains(&inst_prop, &context.euf) {
                            context.assume_prop_fact(inst_prop);
                            cached_pos_edges = None;
                            prove_cache.clear();
                            changed = true;
                        }
                    }
                    already_unfolded.insert((bridge_idx, subj.clone()));
                } else if bridge.can_fold && bridge.param_vars.is_empty() {
                    // Fold: check cheap non-Type defining predicates FIRST (against
                    // precomputed relation edges) before invoking the full type prover
                    // on `inst_base`.
                    let mut non_type_hold = true;
                    let mut type_props: Vec<TypeFact> = Vec::new();
                    for dp in &bridge.defining_props {
                        let inst_prop = substitute_prop_fact(dp, &subst);
                        if let PropFact::Type(tf) = inst_prop {
                            type_props.push(tf);
                        } else {
                            if cached_pos_edges.is_none()
                                && registry.stage5.has_relation_tier1
                                && !context.prop_facts.facts().is_empty()
                            {
                                cached_pos_edges =
                                    Some(collect_positive_relation_edges(context, registry));
                            }
                            if !prop_holds_fast_with_edges(
                                &inst_prop,
                                cached_pos_edges.as_deref(),
                                context,
                                registry,
                            ) {
                                non_type_hold = false;
                                break;
                            }
                        }
                    }
                    if non_type_hold {
                        let inst_base = substitute_type_fact(&bridge.base_fact, &subst);
                        if cached_has_direct_or_subtype_fact(
                            &mut prove_cache,
                            &inst_base,
                            context,
                            registry,
                        ) && type_props.iter().all(|tf| {
                            cached_has_direct_or_subtype_fact(
                                &mut prove_cache,
                                tf,
                                context,
                                registry,
                            )
                        }) {
                            context.add_direct_fact_only(inst_ref);
                            prove_cache.clear();
                            changed = true;
                        }
                    }
                }
            }
        }

        // B. Shape 2: Conditional refinement promotion (`AutoPromotionRule`).
        for rule in &registry.stage5.auto_promotions {
            if rule.source_theorem.is_some() && rule.source_theorem == current_sig {
                continue;
            }
            for subj in &subjects {
                let mut subst = HashMap::new();
                subst.insert(rule.subject_var.clone(), subj.clone());
                if satisfy_type_fact_premises(
                    &rule.premises,
                    &rule.param_vars,
                    &mut subst,
                    context,
                    registry,
                ) {
                    let inst_concl = substitute_type_fact(&rule.conclusion, &subst);
                    if !context.facts_slice().contains(&inst_concl) {
                        context.add_direct_fact_only(inst_concl);
                        prove_cache.clear();
                        changed = true;
                    }
                }
            }
        }

        // C. Shape 3: Derived characterization bridge (`AutoBridgeRule`).
        for rule in &registry.stage5.auto_bridges {
            if rule.source_theorem.is_some() && rule.source_theorem == current_sig {
                continue;
            }
            for subj in &subjects {
                let mut subst = HashMap::new();
                subst.insert(rule.subject_var.clone(), subj.clone());
                if !satisfy_type_fact_premises(
                    &rule.base_premises,
                    &rule.param_vars,
                    &mut subst,
                    context,
                    registry,
                ) {
                    continue;
                }
                let inst_ref = substitute_type_fact(&rule.refinement, &subst);
                let inst_pred = substitute_prop_fact(&rule.predicate, &subst);
                let has_ref =
                    cached_has_direct_or_subtype_fact(&mut prove_cache, &inst_ref, context, registry);
                if cached_pos_edges.is_none()
                    && registry.stage5.has_relation_tier1
                    && !context.prop_facts.facts().is_empty()
                {
                    cached_pos_edges = Some(collect_positive_relation_edges(context, registry));
                }
                let has_pred = prop_holds_fast_with_edges(
                    &inst_pred,
                    cached_pos_edges.as_deref(),
                    context,
                    registry,
                );

                if has_ref && !has_pred {
                    context.assume_prop_fact(inst_pred);
                    cached_pos_edges = None;
                    prove_cache.clear();
                    changed = true;
                } else if has_pred && !has_ref {
                    context.add_direct_fact_only(inst_ref);
                    prove_cache.clear();
                    changed = true;
                }
            }
        }

        if changed {
            changed_any = true;
        } else {
            break;
        }
    }

    changed_any
}

fn collect_active_subjects(context: &TypeContext) -> Vec<String> {
    let mut subjects = Vec::new();
    let mut push = |s: &str| {
        if !s.is_empty() && !subjects.iter().any(|x| x == s) {
            subjects.push(s.to_owned());
        }
    };
    for fact in context.facts_slice() {
        push(fact_subject(fact));
    }
    for prop in context.prop_facts.facts() {
        match prop {
            PropFact::Type(tf) => push(fact_subject(tf)),
            PropFact::Eq { left, right } | PropFact::Neq { left, right } => {
                push(left);
                push(right);
            }
            PropFact::Atom(AtomFact::Binary { left, right, .. }) => {
                push(left);
                push(right);
            }
            PropFact::Atom(AtomFact::Command { args, .. })
            | PropFact::Atom(AtomFact::InfixCommand { args, .. }) => {
                for a in args {
                    push(a);
                }
            }
            _ => {}
        }
    }
    subjects
}

fn prop_holds_fast_with_edges(
    prop: &PropFact,
    pos_edges: Option<&[(BinaryTargetKey, String, String)]>,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> bool {
    match prop {
        PropFact::Type(tf) => context.has_direct_or_subtype_fact(tf, registry),
        PropFact::AllOf(parts) => parts
            .iter()
            .all(|p| prop_holds_fast_with_edges(p, pos_edges, context, registry)),
        _ => {
            context.prop_facts.contains(prop, &context.euf)
                || prove_goal_tier1_with_edges(prop, pos_edges, context, registry)
        }
    }
}

fn rebind_fact_subject_simple(fact: &TypeFact, new_subject: &str) -> TypeFact {
    match fact {
        TypeFact::Is { ty, signature, .. } => TypeFact::Is {
            subject: new_subject.to_owned(),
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
            subject: new_subject.to_owned(),
            ty: ty.clone(),
            signature: signature.clone(),
            base_ty: base_ty.clone(),
            base_signature: base_signature.clone(),
        },
        TypeFact::Spec {
            operator, target, ..
        } => TypeFact::Spec {
            subject: new_subject.to_owned(),
            operator: operator.clone(),
            target: target.clone(),
        },
        TypeFact::InfixSpec {
            signature,
            args,
            target,
            ..
        } => TypeFact::InfixSpec {
            subject: new_subject.to_owned(),
            signature: signature.clone(),
            args: args.clone(),
            target: target.clone(),
        },
        TypeFact::MemberOf { collection, .. } => TypeFact::MemberOf {
            subject: new_subject.to_owned(),
            collection: collection.clone(),
        },
        TypeFact::FunctionType {
            inputs,
            output,
            variadic_input,
            ..
        } => TypeFact::FunctionType {
            subject: new_subject.to_owned(),
            inputs: inputs.clone(),
            output: output.clone(),
            variadic_input: *variadic_input,
        },
    }
}

// =============================================================================
// Prover Entry Points (Called by `prove_prop_fact` and `prove_fact_threaded`)
// =============================================================================

/// Attempts to prove a lowered `PropFact` using Stage 5 Tier 1 (relation graph,
/// order properties, algebraic EUF normalization) and Tier 2 (Shape 1 closure,
/// Shape 2 promotion, Shape 3 bridges, direct `Refines:` bridges).
pub(super) fn prove_prop_fact_stage5(
    context: &TypeContext,
    goal: &PropFact,
    registry: &SignatureRegistry,
) -> bool {
    if registry.stage5.is_empty() || context.in_stage5_enrichment.get() {
        return false;
    }

    let mut scratch = context.clone();
    scratch.in_stage5_enrichment.set(true);

    // Enrich any compound expressions appearing inside `goal` bottom-up!
    enrich_prop_fact_expressions(goal, &mut scratch, registry);
    saturate_stage5_fixpoint(&mut scratch, registry);

    prove_prop_in_saturated(&scratch, goal, registry)
}

/// Attempts to prove a single `TypeFact` using Stage 5 Tier 1 & Tier 2
/// (e.g., `x^2 + 1 is? \(positive)::real`, `x is? \(positive)::real` from `x > 0`,
/// `X is? \(normal)::topological.space` from `compact` + `hausdorff`).
pub(super) fn prove_type_fact_stage5(
    context: &TypeContext,
    required: &TypeFact,
    registry: &SignatureRegistry,
) -> bool {
    if registry.stage5.is_empty() || context.in_stage5_enrichment.get() {
        return false;
    }

    let mut scratch = context.clone();
    scratch.in_stage5_enrichment.set(true);

    // Enrich the subject expression (and any EUF-equivalent expressions, e.g.
    // from `let: a := y + x^2`) bottom-up.
    let mut changed = false;
    let mut per_subject_dirty = true;
    let subj = fact_subject(required);
    let equiv_keys = scratch.euf.equivalent_keys(subj);
    for key in equiv_keys {
        if let Ok(expr) = crate::frontend::formulation::parse_expression(&key) {
            changed |= enrich_expr_recursive(
                &expr,
                &mut scratch,
                registry,
                0,
                &mut per_subject_dirty,
            );
        }
    }
    changed |= saturate_stage5_fixpoint(&mut scratch, registry);

    if changed && prove_fact(required, &scratch, registry) {
        return true;
    }
    prove_goal_tier1(&PropFact::Type(required.clone()), &scratch, registry)
}

fn enrich_prop_fact_expressions(
    prop: &PropFact,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    if !registry.stage5.has_algebraic_tier1 && registry.stage5.auto_closures.is_empty() {
        return;
    }
    let mut keys = Vec::new();
    collect_keys_in_prop_fact(prop, &mut keys);
    let mut per_subject_dirty = true;
    for key in keys {
        if let Ok(expr) = crate::frontend::formulation::parse_expression(&key) {
            enrich_expr_recursive(&expr, context, registry, 0, &mut per_subject_dirty);
        }
    }
}

fn collect_keys_in_prop_fact(prop: &PropFact, out: &mut Vec<String>) {
    match prop {
        PropFact::Type(tf) => out.push(fact_subject(tf).to_owned()),
        PropFact::Eq { left, right } | PropFact::Neq { left, right } => {
            out.push(left.clone());
            out.push(right.clone());
        }
        PropFact::Not(inner) => collect_keys_in_prop_fact(inner, out),
        PropFact::AllOf(xs) | PropFact::AnyOf(xs) | PropFact::OneOf(xs) => {
            for x in xs {
                collect_keys_in_prop_fact(x, out);
            }
        }
        PropFact::If {
            premises,
            conclusions,
        } => {
            for p in premises {
                collect_keys_in_prop_fact(p, out);
            }
            for c in conclusions {
                collect_keys_in_prop_fact(c, out);
            }
        }
        PropFact::Iff { left, right } => {
            collect_keys_in_prop_fact(left, out);
            collect_keys_in_prop_fact(right, out);
        }
        PropFact::Atom(AtomFact::Binary { left, right, .. }) => {
            out.push(left.clone());
            out.push(right.clone());
        }
        PropFact::Atom(AtomFact::Command { args, .. })
        | PropFact::Atom(AtomFact::InfixCommand { args, .. }) => {
            out.extend(args.iter().cloned());
        }
        PropFact::Atom(AtomFact::Expr(e)) => out.push(e.clone()),
        _ => {}
    }
}

fn prove_prop_in_saturated(
    ctx: &TypeContext,
    goal: &PropFact,
    registry: &SignatureRegistry,
) -> bool {
    if ctx.prop_facts.contains(goal, &ctx.euf) {
        return true;
    }
    if prove_goal_tier1(goal, ctx, registry) {
        return true;
    }
    match goal {
        PropFact::Type(tf) => prove_fact(tf, ctx, registry),
        PropFact::Not(inner) => {
            let norm = inner.clone().negate();
            if !matches!(norm, PropFact::Not(_)) {
                return prove_prop_in_saturated(ctx, &norm, registry);
            }
            false
        }
        PropFact::AllOf(items) => items
            .iter()
            .all(|i| prove_prop_in_saturated(ctx, i, registry)),
        PropFact::AnyOf(items) => items
            .iter()
            .any(|i| prove_prop_in_saturated(ctx, i, registry)),
        PropFact::If {
            premises,
            conclusions,
        } => {
            let mut local = ctx.clone();
            for p in premises {
                local.assume_prop_fact(p.clone());
            }
            saturate_stage5_fixpoint(&mut local, registry);
            conclusions
                .iter()
                .all(|c| prove_prop_in_saturated(&local, c, registry))
        }
        PropFact::Iff { left, right } => {
            let fwd = PropFact::If {
                premises: vec![(**left).clone()],
                conclusions: vec![(**right).clone()],
            };
            let rev = PropFact::If {
                premises: vec![(**right).clone()],
                conclusions: vec![(**left).clone()],
            };
            prove_prop_in_saturated(ctx, &fwd, registry)
                && prove_prop_in_saturated(ctx, &rev, registry)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventLog;
    use crate::frontend::formulation::parse_anonymous_binary_pattern;
    use crate::frontend::{ParsedSourceFile, SourceFileViewMetadata, parse_document};
    use std::path::PathBuf;

    fn check_src(src: &str) -> Vec<String> {
        let mut log = EventLog::new();
        let doc = parse_document(src, &mut log);
        if log.has_errors() {
            return log
                .events()
                .iter()
                .filter_map(|e| e.as_message().map(|m| m.message.clone()))
                .collect();
        }
        let parsed = ParsedSourceFile {
            path: PathBuf::from("test.mlg"),
            source: src.to_owned(),
            document: doc,
            item_ids: Vec::new(),
            view_metadata: SourceFileViewMetadata::default(),
        };
        check_documents_collecting_type_info_with_options(&[parsed], &mut log, None, true);
        log.events()
            .iter()
            .filter_map(|e| {
                e.as_message()
                    .filter(|m| m.level == Level::Error)
                    .map(|m| m.message.clone())
            })
            .collect()
    }

    #[test]
    fn parses_anonymous_binary_patterns_and_rejects_named_operands() {
        assert!(parse_anonymous_binary_pattern("_ + _").is_ok());
        assert!(parse_anonymous_binary_pattern("_ <= _").is_ok());
        assert!(parse_anonymous_binary_pattern(r"_ \.real.gt./ _").is_ok());
        assert!(parse_anonymous_binary_pattern(r"_ \:subset:/ _").is_ok());
        assert!(parse_anonymous_binary_pattern(r#"_ "in" _"#).is_ok());
        assert!(parse_anonymous_binary_pattern(r"\divides{_, _}").is_ok());
        assert!(parse_anonymous_binary_pattern("f(_, _)").is_ok());

        // Named variables and named placeholders MUST be rejected.
        assert!(parse_anonymous_binary_pattern("x + y").is_err());
        assert!(parse_anonymous_binary_pattern("x_ + y_").is_err());
        assert!(parse_anonymous_binary_pattern(r"x \.real.gt./ y").is_err());
        assert!(parse_anonymous_binary_pattern(r"\divides{a, b}").is_err());
    }

    #[test]
    fn tier1_relation_order_properties_and_antisymmetry_euf() {
        let src = r#"
[\real]
Declares: x
Appendix:
. called: "real"


[x \.real.le./ y]
States:
when: x, y is? \real
that: x = y
Appendix:
. written: "x? \le y?"
. properties:
  . reflexive:
    by: \le.refl
  . antisymmetric:
    by: \le.antisym
  . transitive:
    by: \le.trans
  . total:
    by: \le.total


[x \.real.lt./ y]
States:
when: x, y is? \real
that: x != y
Appendix:
. written: "x? < y?"
. properties:
  . irreflexive:
    by: \lt.irrefl
  . asymmetric:
    by: \lt.asym
  . transitive:
    by: \lt.trans
  . total:
    by: \lt.total
  . strictOf: _ \.real.le./ _
    by: \lt.strict.of.le


[x \.real.gt./ y]
States:
when: x, y is? \real
that: y \.real.lt./ x
Appendix:
. written: "x? > y?"
. properties:
  . converseOf: _ \.real.lt./ _
    by: \gt.converse.lt


[\le.refl]
Axiom:
given: a is \real
then: a \.real.le./ a


[\le.antisym]
Axiom:
given: a, b is \real
where:
. a \.real.le./ b
. b \.real.le./ a
then: a = b


[\le.trans]
Axiom:
given: a, b, c is \real
where:
. a \.real.le./ b
. b \.real.le./ c
then: a \.real.le./ c


[\le.total]
Axiom:
given: a, b is \real
then:
. anyOf:
  . a \.real.le./ b
  . b \.real.le./ a


[\lt.irrefl]
Axiom:
given: a is \real
then:
. not: a \.real.lt./ a


[\lt.asym]
Axiom:
given: a, b is \real
where: a \.real.lt./ b
then:
. not: b \.real.lt./ a


[\lt.trans]
Axiom:
given: a, b, c is \real
where:
. a \.real.lt./ b
. b \.real.lt./ c
then: a \.real.lt./ c


[\lt.total]
Axiom:
given: a, b is \real
then:
. anyOf:
  . a \.real.lt./ b
  . a = b
  . b \.real.lt./ a


[\lt.strict.of.le]
Axiom:
given: a, b is \real
then: a \.real.lt./ b
iff:
. allOf:
  . a \.real.le./ b
  . a != b


[\gt.converse.lt]
Axiom:
given: a, b is \real
then: a \.real.gt./ b
iff: b \.real.lt./ a


[\use.gt]
Axiom:
given: x, y is \real
where: x \.real.gt./ y
then: x != y


[\use.eq]
Axiom:
given: x, y is \real
where: x = y
then: x = y


[\test.mixed.chain]
Theorem:
given: a, b, c is \real
where:
. a \.real.lt./ b
. b \.real.le./ c
then: c \.real.gt./ a
Appendix:
. justification:
  . have: c != a
    by: \use.gt


[\test.antisym.cycle]
Theorem:
given: a, b, c is \real
where:
. a \.real.le./ b
. b \.real.le./ c
. c \.real.le./ a
then: a = c
Appendix:
. justification:
  . have: a = c
    by: \use.eq


[\test.total.negation]
Theorem:
given: x, y is \real
where:
. not: x \.real.le./ y
then: x \.real.gt./ y
Appendix:
. justification:
  . have: x != y
    by: \use.gt
"#;
        let errors = check_src(src);
        assert!(errors.is_empty(), "unexpected errors: {errors:#?}");
    }

    #[test]
    fn tier1_algebraic_euf_and_structure_inheritance() {
        let src = r#"
[\set]
Declares: X
Appendix:
. called: "set"


[\binop:on{X}]
Declares: x_ * y_ is (_ is \set, _ is \set) -> (_ is \set)
when: X is? \set
Appendix:
. called: "binary operation"


[\monoid]
Declares: M ::= (X, *, e)
specifies:
. X is \set
. * is \binop:on{X}
. e is \set
satisfies:
. [assoc]
  forAll: a, b, c is \set
  then: (a * b) * c = a * (b * c)
. [left.id]
  forAll: a is \set
  then: e * a = a
. [right.id]
  forAll: a is \set
  then: a * e = a
Appendix:
. called: "monoid"
. properties:
  . for: _ * _
    has:
    . associative:
      by: (:assoc:)
    . identity: e
      by:
      . (:left.id:)
      . (:right.id:)


[\group]
Declares: G ::= (X, *, e) is \monoid via (X, *, e)
Appendix:
. called: "group"


[\(abelian)::group]
Refines: G ::= (X, *, e)
satisfies:
. [comm]
  forAll: a, b is \set
  then: a * b = b * a
Appendix:
. adjective: "abelian"
. properties:
  . for: _ * _
    has:
    . commutative:
      by: (:comm:)


[\use.eq]
Axiom:
given: u, v is \set
where: u = v
then: u = v


[\test.abelian.ac.identity]
Theorem:
given:
. G ::= (X, *, e) is \(abelian)::group
. a, b, c is \set
then: (a * (b * e)) * c = c * (b * a)
Appendix:
. justification:
  . have: (a * (b * e)) * c = c * (b * a)
    by: \use.eq
"#;
        let errors = check_src(src);
        assert!(errors.is_empty(), "unexpected errors: {errors:#?}");
    }

    #[test]
    fn tier2_automatic_closure_promotion_bridge_and_direct_refines() {
        let src = r#"
[\real]
Declares: x
Appendix:
. called: "real"


[\zero]
Defines: z is \real
Appendix:
. written: "0"


[\one]
Defines: u is \real
Appendix:
. written: "1"


[x \.lt./ y]
States:
when: x, y is? \real
that: x != y
Appendix:
. written: "x? < y?"
. properties:
  . irreflexive:
    by: \lt.irrefl


[x \.gt./ y]
States:
when: x, y is? \real
that: y \.lt./ x
Appendix:
. written: "x? > y?"
. properties:
  . converseOf: _ \.lt./ _
    by: \gt.conv.lt


[\lt.irrefl]
Axiom:
given: a is \real
then:
. not: a \.lt./ a


[\gt.conv.lt]
Axiom:
given: a, b is \real
then: a \.gt./ b
iff: b \.lt./ a


[x \.add./ y]
Defines: s is \real
when: x, y is? \real
Appendix:
. written: "x? + y?"
. properties:
  . commutative:
    by: \add.comm


[\add.comm]
Axiom:
given: a, b is \real
then: (a \.add./ b) = (b \.add./ a)


[\sq{x}]
Defines: y is \real
when: x is? \real
Appendix:
. written: "x?^2"


[\(nonnegative)::real]
Refines: x
Appendix:
. adjective: "nonnegative"


[\(positive)::real]
Refines: x
satisfies: x \.gt./ \zero
Appendix:
. adjective: "positive"


[\(nonzero)::real]
Refines: x
satisfies: x != \zero
Appendix:
. adjective: "nonzero"


[\inv{x}]
Defines: y is \real
when: x is? \(nonzero)::real
Appendix:
. written: "1 / x?"


[\sq.nonneg]
Axiom:
given: x is \real
then: \sq{x} is? \(nonnegative)::real
Appendix:
. properties:
  . automatic:


[\nonneg.plus.pos]
Axiom:
given:
. x is \(nonnegative)::real
. y is \(positive)::real
then: x \.add./ y is? \(positive)::real
Appendix:
. properties:
  . automatic:


[\test.x2.plus.one.nonzero]
Theorem:
given: x, y is \real
where: y \.gt./ \zero
then: \inv{y \.add./ \sq{x}} = \inv{y \.add./ \sq{x}}
"#;
        let errors = check_src(src);
        assert!(errors.is_empty(), "unexpected errors: {errors:#?}");
    }

    #[test]
    fn tier2_shape2_promotion_and_shape3_bridge() {
        let src = r#"
[\space]
Declares: X
Appendix:
. called: "space"


[\(compact)::space]
Refines: X
Appendix:
. adjective: "compact"


[\(hausdorff)::space]
Refines: X
Appendix:
. adjective: "hausdorff"


[\(normal)::space]
Refines: X
Appendix:
. adjective: "normal"


[\needs.normal{X}]
Defines: Y is \space
when: X is? \(normal)::space
Appendix:
. called: "needs normal"


[\compact.hausdorff.normal]
Theorem:
given: X is \space
where:
. X is? \(compact)::space
. X is? \(hausdorff)::space
then: X is? \(normal)::space
Appendix:
. properties:
  . automatic:


[\(special)::space]
Refines: X
Appendix:
. adjective: "special"


[\has.witness{X}]
States:
when: X is? \space
that: X = X
Appendix:
. called: "has witness"


[\special.iff.witness]
Theorem:
given: X is \space
then: X is? \(special)::space
iff: \has.witness{X}
Appendix:
. properties:
  . automatic:


[\needs.special{X}]
Defines: Y is \space
when: X is? \(special)::space
Appendix:
. called: "needs special"


[\test.promotion.and.bridge]
Theorem:
given: X is \space
where:
. X is? \(compact)::space
. X is? \(hausdorff)::space
. \has.witness{X}
then: \needs.normal{X} = \needs.special{X}
"#;
        let errors = check_src(src);
        assert!(errors.is_empty(), "unexpected errors: {errors:#?}");
    }

    #[test]
    fn rejects_invalid_property_shapes_conjectures_and_bad_automatic() {
        let src = r#"
[\real]
Declares: x
Appendix:
. called: "real"


[\bad.conj]
Conjecture:
given: a, b is \real
then: a \.op./ b = b \.op./ a


[\wrong.thm]
Axiom:
given: a is \real
then: a = a


[x \.op./ y]
Defines: z is \real
when: x, y is? \real
Appendix:
. written: "x? \oplus y?"
. properties:
  . commutative:
    by: \bad.conj
  . associative:
    by: \wrong.thm


[\bad.auto]
Axiom:
given: x is \real
then:
. exists: y is \real
  suchThat: y = x
Appendix:
. properties:
  . automatic:
"#;
        let errors = check_src(src);
        assert!(
            errors.iter().any(|e| e.contains("Conjecture")),
            "expected Conjecture rejection, got: {errors:#?}"
        );
        assert!(
            errors.iter().any(|e| e.contains("canonical `associative:` shape")),
            "expected canonical shape rejection, got: {errors:#?}"
        );
        assert!(
            errors.iter().any(|e| e.contains("`. automatic:`")),
            "expected invalid automatic shape rejection, got: {errors:#?}"
        );
    }
}
