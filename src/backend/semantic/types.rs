use super::*;
use std::cell::RefCell;

pub(super) const BUILTIN_EXPRESSION_SIGNATURE: &str = "\\\\expression";

pub(super) const BUILTIN_STATEMENT_SIGNATURE: &str = "\\\\statement";

pub(super) const BUILTIN_SPECIFICATION_SIGNATURE: &str = "\\\\specification";

pub(super) const BUILTIN_TYPE_SIGNATURE: &str = "\\\\type";

pub(super) const BUILTIN_ANYTHING_SIGNATURE: &str = "\\\\anything";

pub(super) const BUILTIN_SYMBOL_SIGNATURE: &str = "\\\\symbol";

pub(super) const BUILTIN_SYMBOLIC_FORM_SIGNATURE: &str = "\\\\symbolicForm";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SignatureShape {
    pub(super) signature: String,
    pub(super) arg_groups: Vec<ArgGroupShape>,
    pub(super) fallback_shapes: Vec<SignatureShape>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HeaderShape {
    pub(super) shape: SignatureShape,
    pub(super) parameters: Vec<String>,
    pub(super) hidden_parameters: Vec<String>,
    pub(super) type_key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ArgDelimiter {
    Curly,
    Paren,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ArgGroupShape {
    pub(super) delimiter: ArgDelimiter,
    pub(super) count: ArgCount,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ArgCount {
    Exact(usize),
    /// A semicolon-separated matrix argument. The row lengths are retained so
    /// ragged inputs can be rejected with the same shape diagnostic.
    Exact2D {
        row_lengths: Vec<usize>,
    },
    /// Leading fixed parameters (`fixed`) followed by one or more variadic arguments.
    /// Equal non-`None` length names across groups require those groups to receive
    /// the same number of variadic arguments.
    Variadic {
        fixed: usize,
        length: Option<String>,
    },
    /// A rectangular, nonempty two-dimensional variadic curly argument.
    Variadic2D {
        row_length: Option<String>,
        column_length: Option<String>,
    },
    /// A call-site curly argument group containing one or more 1D variadic slices.
    VariadicCall {
        leading_fixed: usize,
        total_expressions: usize,
        symbolic_length: Option<String>,
    },
    /// A call-site curly argument group containing a 2D variadic slice.
    VariadicCall2D,
}

#[derive(Clone, Debug)]
pub(super) struct DefinitionEntry {
    pub(super) kind: DefinitionKind,
    pub(super) shape: SignatureShape,
    pub(super) path: PathBuf,
    pub(super) position: Option<SourcePosition>,
    pub(super) placeholder_pattern: Option<PlaceholderSignaturePattern>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PlaceholderSignaturePattern {
    pub(super) general_signature: String,
    pub(super) mapping_arity: MappingArity,
    pub(super) selectors: Vec<MappingSelectorPattern>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MappingArity {
    Exact(usize),
    Variadic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MappingSelectorPattern {
    Exact(usize),
    Arbitrary,
    Variadic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PlaceholderInvocation {
    pub(super) signature: String,
    pub(super) general_signature: String,
    pub(super) mapping_arity: usize,
    pub(super) selected_positions: Vec<usize>,
}

#[derive(Clone, Debug)]
pub(super) struct DefinitionTypeInfo {
    pub(super) signature: String,
    pub(super) type_key: String,
    pub(super) parameters: Vec<String>,
    pub(super) arg_groups: Vec<ArgGroupShape>,
    pub(super) variadic_parameters: Vec<VariadicParameter>,
    pub(super) hidden_parameters: Vec<String>,
    pub(super) using_parameters: Vec<String>,
    pub(super) given_parameters: Vec<String>,
    pub(super) requirements: Vec<TypeFact>,
    pub(super) outputs: Vec<TypeFact>,
    pub(super) substitutions: Vec<(String, String)>,
    /// The subject introduced by a `Defines:`/`Realizes:` target. Component
    /// facts can refer back to this owner and must replace it when the command
    /// is destructured or accessed directly.
    pub(super) defined_subject: Option<String>,
    /// Normalized key of the `:=` expression on a `Defines:`/`Realizes:` target
    /// (when present), so a target that omits `is <type>` and assigns a defined
    /// command value (`Y := \cmd{...}`) inherits that command's output facts.
    pub(super) defined_value: Option<String>,
    pub(super) described: Option<String>,
    /// The structural shape of the subject in the `Declares:` target, normalized
    /// so a named form such as `G ::= (X, *, e)` is represented as a name subject
    /// plus a tuple expansion. `Refines:` may repeat this shape or omit a suffix.
    pub(super) described_subject_shape: Option<TargetShape>,
    /// The optional expansion shape in the normalized `Declares:` target, such
    /// as the output name in `f(x__) ::= y_` or the tuple in
    /// `G ::= (X, *, e)`.
    pub(super) described_expansion_shape: Option<TargetShape>,
    /// For a type described with a destructuring target `Name ::= (c1, ..., cn)`,
    /// the type facts of the components in tuple order (each fact's subject is a
    /// component name). Lets another definition that destructures a value of this
    /// type (e.g. a parameter `{M ::= (X, *)}` with `M is \magma`) recover the
    /// component types positionally. Empty when the target is not a tuple.
    pub(super) component_types: Vec<TypeFact>,
    /// Additive refined-type facts carried by tuple components. These stay
    /// separate from `component_types` so strengthening a component preserves
    /// its original fact while accumulating adjective refinements.
    pub(super) component_refinements: Vec<TypeFact>,
    /// Structural shape of each component in a destructuring `Declares:` target.
    /// Names are intentionally ignored, while distinctions such as a value versus
    /// an operator component are retained so `Refines: G ::= (...)` can be checked
    /// positionally against the base type.
    pub(super) component_shapes: Vec<TargetShape>,
    /// Element pattern and declared element facts for a type described by a set
    /// target (`Declares: X ::= {x__ : ...}`).  Command arguments that are set
    /// literals use this metadata for structural compatibility checks instead of
    /// requiring a nominal `literal is Type` fact.
    pub(super) set_element_target: Option<SetTarget>,
    pub(super) set_element_types: Vec<TypeFact>,
    /// Destructuring parameters in this definition's header (e.g. the `M ::= (X, *)`
    /// in `\magma.element:of{M ::= (X, *)}`), with their component names and types.
    /// Lets a provided-symbol capability's reduction target that mentions those
    /// components (`x_ |M.*| y_`) resolve them when the capability is applied.
    pub(super) parameter_destructurings: Vec<DestructuredParameter>,
    /// Inferred parameters introduced by `?`-suffixed names in the `when:`
    /// requirements (e.g. `A`, `B` in `g is \function:on{A?}:to{B?}`). At a use
    /// site these are solved by unifying the mentioning requirement against a
    /// fact already known about its subject.
    pub(super) inferred_parameters: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DestructuredParameter {
    pub(super) name: String,
    pub(super) components: Vec<String>,
    /// The parameter's declared type (e.g. `\magma` for `{M ::= (X, *)}` with
    /// `when: M is \magma`). Component types are resolved from this type's own
    /// component types lazily, so collection order does not matter.
    pub(super) type_signature: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum TypeFact {
    Is {
        subject: String,
        ty: String,
        signature: String,
    },
    Spec {
        subject: String,
        operator: String,
        target: String,
    },
    InfixSpec {
        subject: String,
        signature: String,
        args: Vec<String>,
        target: String,
    },
    RefinedIs {
        subject: String,
        ty: String,
        signature: String,
        base_ty: String,
        base_signature: String,
    },
    MemberOf {
        subject: String,
        collection: String,
    },
    FunctionType {
        subject: String,
        inputs: Vec<FunctionTypeFactSpec>,
        output: FunctionTypeFactSpec,
        variadic_input: FunctionVariadicInput,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum FunctionVariadicInput {
    None,
    /// `f(x__)`: multiple call arguments are bundled as one tuple argument.
    Tuple,
    /// `f(x_...)` or `f(x_[i := 1...n])`: any number of call arguments treated separately.
    Separate,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum FunctionTypeFactSpec {
    Is { ty: String, signature: String },
    Spec { operator: String, target: String },
}

#[derive(Clone, Debug)]
pub(super) struct SpecOperatorRule {
    pub(super) owner_signature: String,
    pub(super) owner_is_defined_value: bool,
    pub(super) owner_parameters: Vec<String>,
    pub(super) source_subject: Option<String>,
    pub(super) source_requires_literal: bool,
    pub(super) placeholder: String,
    pub(super) operator: String,
    pub(super) target: String,
    pub(super) kind: SpecOperatorAliasKind,
    pub(super) target_alias: SpecOperatorAliasTarget,
    pub(super) substitutions: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub(super) struct ProvidedSymbolRule {
    pub(super) owner_signature: String,
    pub(super) owner_subject: String,
    pub(super) source_subject: Option<String>,
    pub(super) key: DisambiguationKey,
    pub(super) parameters: Vec<String>,
    pub(super) target: Expression,
}

#[derive(Clone, Debug)]
pub(super) struct CastAsRule {
    pub(super) owner_signature: String,
    pub(super) owner_subject: String,
    pub(super) source_subject: String,
    pub(super) left: Expression,
    pub(super) right: Expression,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ViewDirection {
    Forward,
    Reverse,
}

#[derive(Clone, Debug)]
pub(super) struct ViewEndpoint {
    pub(super) subject: String,
    pub(super) declaration: DeclarationStatement,
    /// Primary fact for type, refined-type, quoted-spec, or infix-spec endpoints.
    pub(super) fact: Option<TypeFact>,
    /// Direct `Defines:` / `Realizes:` command `(signature, actuals)` for
    /// concrete-value endpoints (`R := \reals`).
    pub(super) concrete_command: Option<(String, Vec<String>)>,
    /// Extra facts assumed on this endpoint (destructured components, `where:`).
    pub(super) where_facts: Vec<TypeFact>,
}

#[derive(Clone, Debug)]
pub(super) struct ViewRule {
    pub(super) signature: String,
    pub(super) canonical: bool,
    pub(super) bidirectional: bool,
    pub(super) using_parameters: Vec<String>,
    pub(super) using_requirements: Vec<TypeFact>,
    pub(super) when_requirements: Vec<TypeFact>,
    pub(super) left: ViewEndpoint,
    pub(super) right: ViewEndpoint,
    pub(super) forward_through: Option<Expression>,
    pub(super) reverse_through: Option<Expression>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ViewStep {
    pub(super) signature: String,
    pub(super) direction: ViewDirection,
}

#[derive(Clone, Debug)]
pub(super) struct TypeExtensionRule {
    pub(super) subtype_signature: String,
    pub(super) subject: String,
    pub(super) parameters: Vec<String>,
    pub(super) target: TypeFact,
}

#[derive(Clone, Debug)]
pub(super) struct RefinementExtensionRule {
    pub(super) subtype_signature: String,
    pub(super) subject: String,
    pub(super) parameters: Vec<String>,
    pub(super) target: RefinementExtensionTarget,
}

#[derive(Clone, Debug)]
pub(super) enum RefinementExtensionTarget {
    Fact(TypeFact),
    DynamicRefinedIs {
        subject: String,
        command: RefinedCommandExpression,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum DisambiguationKey {
    BinaryOperator(String),
    Function { name: String, arity: usize },
    PrefixOperator(String),
    PostfixOperator(String),
}

#[derive(Clone, Debug)]
pub(super) struct DisambiguationRule {
    pub(super) key: DisambiguationKey,
    pub(super) parameters: Vec<String>,
    pub(super) branches: Vec<DisambiguationBranch>,
    pub(super) else_expression: Option<Expression>,
}

#[derive(Clone, Debug)]
pub(super) struct DisambiguationBranch {
    pub(super) requirements: Vec<TypeFact>,
    pub(super) substitutions: Vec<(String, String)>,
    pub(super) to: Expression,
}

/// The form of the object a definition declares, compared across the members of
/// a top-level `Equivalent:` item (its "target shape" — rule 2). Two members can
/// be interchangeable only if they declare the same shape of object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TargetShape {
    Name,
    Function(usize),
    VariadicFunction(usize),
    Tuple(usize),
    Set,
    Operator,
    Statement,
    /// A subject whose shape is not one of the comparable cases above (e.g. a
    /// multi-subject declaration). Two `Other`s compare equal, so exotic subjects
    /// are treated leniently rather than reported as a spurious mismatch.
    Other,
}

/// Precomputed facts about a definition that are needed to validate a top-level
/// `Equivalent:` item but are not otherwise recoverable from the registry by
/// signature alone. Built in pass 1 (which has the defining item's AST).
#[derive(Clone, Debug)]
pub(super) struct DefinitionSummary {
    pub(super) target_shape: TargetShape,
}

/// One command in an equivalence class declared by a top-level `Equivalent:`
/// item (a `to:` member, or the class-naming header itself).
#[derive(Clone, Debug)]
pub(super) struct EquivalenceMember {
    pub(super) signature: String,
    /// The header parameter names this member's arguments correspond to, in the
    /// order the member lists them.
    pub(super) params: Vec<String>,
}

/// A set of mutually interchangeable commands declared by one `Equivalent:` item.
/// Membership is by command signature; a value known to be one member is treated
/// as every other member instantiated at the same header parameters.
#[derive(Clone, Debug)]
pub(super) struct EquivalenceClass {
    pub(super) members: Vec<EquivalenceMember>,
}

impl EquivalenceClass {
    pub(super) fn member(&self, signature: &str) -> Option<&EquivalenceMember> {
        self.members
            .iter()
            .find(|member| member.signature == signature)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DefinitionKind {
    Declares,
    Defines,
    Realizes,
    Refines,
    States,
    Axiom,
    Theorem,
    Conjecture,
    Example,
    Equivalent,
    Views,
}

impl DefinitionKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Declares => "Declares",
            Self::Defines => "Defines",
            Self::Realizes => "Realizes",
            Self::Refines => "Refines",
            Self::States => "States",
            Self::Axiom => "Axiom",
            Self::Theorem => "Theorem",
            Self::Conjecture => "Conjecture",
            Self::Example => "Example",
            Self::Equivalent => "Equivalent",
            Self::Views => "Views",
        }
    }
}

#[derive(Default)]
pub(super) struct SignatureRegistry {
    pub(super) definitions: HashMap<String, DefinitionEntry>,
    /// General command signature to the placeholder-specialized definitions
    /// sharing it, in source registration order.
    pub(super) placeholder_definitions: HashMap<String, Vec<String>>,
    pub(super) definition_summaries: HashMap<String, DefinitionSummary>,
    pub(super) equivalence_classes: Vec<EquivalenceClass>,
    pub(super) type_infos: HashMap<String, DefinitionTypeInfo>,
    pub(super) spec_rules: Vec<SpecOperatorRule>,
    pub(super) spec_rules_by_operator: HashMap<String, Vec<usize>>,
    pub(super) extension_rules: Vec<TypeExtensionRule>,
    pub(super) extension_rules_by_subtype: HashMap<String, Vec<usize>>,
    pub(super) refinement_extension_rules: Vec<RefinementExtensionRule>,
    pub(super) refinement_extension_rules_by_subtype: HashMap<String, Vec<usize>>,
    pub(super) refinement_extension_rules_by_prefix: HashMap<Vec<String>, Vec<usize>>,
    pub(super) disambiguations: Vec<DisambiguationRule>,
    pub(super) disambiguations_by_key: HashMap<DisambiguationKey, Vec<usize>>,
    pub(super) provided_symbols: Vec<ProvidedSymbolRule>,
    pub(super) provided_symbols_by_key: HashMap<DisambiguationKey, Vec<usize>>,
    pub(super) callable_owner_provided_symbols: Vec<usize>,
    pub(super) cast_as_rules: Vec<CastAsRule>,
    pub(super) cast_as_rules_by_owner: HashMap<String, Vec<usize>>,
    pub(super) view_rules: Vec<ViewRule>,
    pub(super) canonical_view_indices: Vec<usize>,
    pub(super) view_rules_by_signature: HashMap<String, usize>,
    /// Propositional connective / short-circuit flow derived directly from each
    /// `States:` item's `that:` block (zero hardcoded operator names — Q3.2).
    pub(super) states_connectives: HashMap<String, StatesConnective>,
    pub(super) collection_type_signatures: Vec<String>,
    /// Maps an abstract `Defines:` signature — one marked `abstractly:` — to the
    /// symbols it specifies but leaves for a `Realizes:` to supply.
    pub(super) abstract_declarations: HashMap<String, AbstractDeclaration>,
    /// Maps a set-defining command signature (a `Defines` whose `:=` value is a
    /// set literal) to that set-builder body, so membership in a use of the
    /// command can be reduced to the body's element condition.
    pub(super) collection_bodies: HashMap<String, SetExpression>,
    pub(super) numeric_specifications: NumericSpecifications,
    /// Stage 4 registered `Axiom:` and `Theorem:` items for verified `by:` checking
    /// and offline `mlg justify` search.
    pub(super) theorem_items: HashMap<String, RegisteredTheorem>,
    /// Stage 4 precomputed cycle diagnostics (`item_signature -> cycle chain`) for
    /// cyclic justification graphs across theorems/axioms.
    pub(super) justification_cycles: HashMap<String, String>,
    /// Stage 5 library-driven Tier 1 property annotations, Tier 2 `. automatic:`
    /// rules, and direct `Refines:` bidirectional bridges.
    pub(super) stage5: Stage5Registry,
    /// Opt-in recorder populated only during `mlg justify` to collect failed
    /// requirement obligations without overhead during normal `mlg check`.
    pub(super) obligation_recorder: RefCell<Option<Vec<FailedObligation>>>,
    /// Set only while a type-info pass walks a document, to collect the type the
    /// checker resolves for each expression it visits. The registry is the one
    /// value already threaded through every check function, so hanging the
    /// recorder off it keeps the walk's signatures unchanged; an ordinary check
    /// leaves it `None` and pays a null check per expression.
    pub(super) recorder: RefCell<Option<TypeRecorder>>,
}

impl SignatureRegistry {
    pub(super) fn push_spec_rule(&mut self, rule: SpecOperatorRule) {
        let idx = self.spec_rules.len();
        self.spec_rules_by_operator
            .entry(rule.operator.clone())
            .or_default()
            .push(idx);
        self.spec_rules.push(rule);
    }

    pub(super) fn spec_rules_for(&self, operator: &str) -> impl Iterator<Item = &SpecOperatorRule> {
        self.spec_rules_by_operator
            .get(operator)
            .into_iter()
            .flat_map(|indices| indices.iter().map(|&idx| &self.spec_rules[idx]))
    }

    pub(super) fn push_extension_rule(&mut self, rule: TypeExtensionRule) {
        let idx = self.extension_rules.len();
        self.extension_rules_by_subtype
            .entry(rule.subtype_signature.clone())
            .or_default()
            .push(idx);
        self.extension_rules.push(rule);
    }

    pub(super) fn extension_rules_for(
        &self,
        subtype: &str,
    ) -> impl Iterator<Item = &TypeExtensionRule> {
        self.extension_rules_by_subtype
            .get(subtype)
            .into_iter()
            .flat_map(|indices| indices.iter().map(|&idx| &self.extension_rules[idx]))
    }

    pub(super) fn push_refinement_extension_rule(&mut self, rule: RefinementExtensionRule) {
        let idx = self.refinement_extension_rules.len();
        self.refinement_extension_rules_by_subtype
            .entry(rule.subtype_signature.clone())
            .or_default()
            .push(idx);
        if let Some(segments) = split_refined_key(&rule.subtype_signature)
            && segments.len() >= 2
        {
            let prefix = segments[..segments.len() - 1].to_vec();
            self.refinement_extension_rules_by_prefix
                .entry(prefix)
                .or_default()
                .push(idx);
        }
        self.refinement_extension_rules.push(rule);
    }

    pub(super) fn refinement_extension_rules_for_subtype(
        &self,
        subtype: &str,
    ) -> impl Iterator<Item = &RefinementExtensionRule> {
        self.refinement_extension_rules_by_subtype
            .get(subtype)
            .into_iter()
            .flat_map(|indices| {
                indices
                    .iter()
                    .map(|&idx| &self.refinement_extension_rules[idx])
            })
    }

    pub(super) fn push_disambiguation(&mut self, rule: DisambiguationRule) {
        let idx = self.disambiguations.len();
        let keys = std::iter::once(rule.key.clone())
            .chain(equivalent_disambiguation_keys(&rule.key));
        for key in keys {
            let entry = self.disambiguations_by_key.entry(key).or_default();
            if !entry.contains(&idx) {
                entry.push(idx);
            }
        }
        self.disambiguations.push(rule);
    }

    pub(super) fn first_disambiguation_for(
        &self,
        key: &DisambiguationKey,
    ) -> Option<&DisambiguationRule> {
        self.disambiguations_by_key
            .get(key)
            .and_then(|indices| indices.first())
            .map(|&idx| &self.disambiguations[idx])
    }

    pub(super) fn has_disambiguation_key(&self, key: &DisambiguationKey) -> bool {
        self.disambiguations_by_key
            .get(key)
            .is_some_and(|indices| !indices.is_empty())
    }

    pub(super) fn disambiguations_for(
        &self,
        key: &DisambiguationKey,
    ) -> impl Iterator<Item = &DisambiguationRule> {
        self.disambiguations_by_key
            .get(key)
            .into_iter()
            .flat_map(|indices| indices.iter().map(|&idx| &self.disambiguations[idx]))
    }

    pub(super) fn push_provided_symbol(&mut self, rule: ProvidedSymbolRule) {
        let idx = self.provided_symbols.len();
        if matches!(
            &rule.key,
            DisambiguationKey::Function { name, .. } if name == &rule.owner_subject
        ) {
            self.callable_owner_provided_symbols.push(idx);
        }
        let keys = std::iter::once(rule.key.clone())
            .chain(equivalent_disambiguation_keys(&rule.key));
        for key in keys {
            let entry = self.provided_symbols_by_key.entry(key).or_default();
            if !entry.contains(&idx) {
                entry.push(idx);
            }
        }
        self.provided_symbols.push(rule);
    }

    pub(super) fn provided_symbols_for(
        &self,
        key: &DisambiguationKey,
    ) -> impl Iterator<Item = &ProvidedSymbolRule> {
        self.provided_symbols_by_key
            .get(key)
            .into_iter()
            .flat_map(|indices| indices.iter().map(|&idx| &self.provided_symbols[idx]))
    }

    pub(super) fn push_cast_as_rule(&mut self, rule: CastAsRule) {
        let idx = self.cast_as_rules.len();
        self.cast_as_rules_by_owner
            .entry(rule.owner_signature.clone())
            .or_default()
            .push(idx);
        self.cast_as_rules.push(rule);
    }

    pub(super) fn cast_as_rules_for(&self, owner: &str) -> impl Iterator<Item = &CastAsRule> {
        self.cast_as_rules_by_owner
            .get(owner)
            .into_iter()
            .flat_map(|indices| indices.iter().map(|&idx| &self.cast_as_rules[idx]))
    }

    pub(super) fn push_view_rule(&mut self, rule: ViewRule) {
        let idx = self.view_rules.len();
        if rule.canonical {
            self.canonical_view_indices.push(idx);
        }
        self.view_rules_by_signature
            .entry(rule.signature.clone())
            .or_insert(idx);
        self.view_rules.push(rule);
    }

    pub(super) fn canonical_view_rules(&self) -> impl Iterator<Item = &ViewRule> {
        self.canonical_view_indices
            .iter()
            .map(|&idx| &self.view_rules[idx])
    }

    pub(super) fn view_rule_by_signature(&self, signature: &str) -> Option<&ViewRule> {
        self.view_rules_by_signature
            .get(signature)
            .map(|&idx| &self.view_rules[idx])
    }
}

/// A `Defines:` marked `abstractly:`, together with what a realization owes it.
///
/// The declaration states a specification for each abstract symbol but no value;
/// a `Realizes:` of it must define every one of them.
#[derive(Clone, Debug, Default)]
pub(super) struct AbstractDeclaration {
    /// The facts stated about symbols the declaration does not define, in source
    /// order. Their subjects are exactly what a `Realizes:` must supply.
    pub(super) abstract_facts: Vec<TypeFact>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct NumericSpecifications {
    pub(super) decimal: Option<NumericTypeSpecification>,
    pub(super) zero_or_positive_int: Option<NumericTypeSpecification>,
    pub(super) positive_int: Option<NumericTypeSpecification>,
    pub(super) int: Option<NumericTypeSpecification>,
}

#[derive(Clone, Debug)]
pub(super) struct NumericTypeSpecification {
    pub(super) ty: String,
    pub(super) signature: String,
}
