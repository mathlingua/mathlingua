#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WritingAlias {
    pub span: Span,
    pub form: FormOrDeclaration,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpressionAliasLhs {
    Form(FormOrDeclaration),
    Command(CommandHeaderNode),
    InfixCommand(InfixCommandHeader),
    /// A member-access capability left-hand side: `x.inv` (member access) or
    /// `x.f(a_)` (member call). The owner must be exactly the definition's
    /// subject.
    Member(MemberAliasLhs),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberAliasLhs {
    pub span: Span,
    /// The owner name; the checker requires it to be exactly the enclosing
    /// definition's `Declares:`/`Defines:`/`Refines:` subject.
    pub owner: String,
    /// The member name — `inv` in `x.inv`, `f` in `x.f(a_)`.
    pub member: String,
    /// The member call's placeholder arguments — `[a_]` in `x.f(a_)`; empty for a
    /// plain member access `x.y`.
    pub arguments: Vec<Placeholder>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpressionAlias {
    pub span: Span,
    pub lhs: ExpressionAliasLhs,
    pub expression: Expression,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpecOperatorAliasTarget {
    /// Several conclusions separated by `;`. Every conclusion follows from the
    /// source; for an equivalence, all conclusions together imply the source.
    Conjunction(Vec<SpecOperatorAliasTarget>),
    IsOrSpec(Box<IsOrSpec>),
    MemberOf(Box<Expression>),
    /// A spec whose subject reuses the placeholder introduced on the left of `:->`,
    /// for example `x_ "in" B` in `x_ "in" A :-> x_ "in" B`.
    PlaceholderSpec(PlaceholderSpecStatement),
    Builtin(Chain),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecOperatorAliasKind {
    Implies,
    Iff,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecOperatorAlias {
    pub span: Span,
    pub kind: SpecOperatorAliasKind,
    pub placeholder_spec: PlaceholderSpecStatement,
    pub target: SpecOperatorAliasTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelHeader {
    pub span: Span,
    pub parts: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorHeader {
    pub span: Span,
    pub parts: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceHeader {
    pub span: Span,
    pub parts: Vec<String>,
    /// Optional part locator (for example `:part{1}` or `:part{I}`).
    pub part: Option<String>,
    /// Optional chapter locator (for example `:chapter{2}` or `:chapter{I}`).
    pub chapter: Option<String>,
    /// Optional section locator (for example `:section{1}` or `:section{1.2}`).
    pub section: Option<String>,
    /// Optional logical page number requested from a PDF resource.
    pub page: Option<u64>,
    /// Optional per-reference PDF page offset override.
    pub offset: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopicHeader {
    pub span: Span,
    pub parts: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    pub span: Span,
    pub parts: Vec<ChainPart>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChainPart {
    Name(String),
    Alias(String),
    Operator(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurlyExpressionArgs {
    pub span: Span,
    pub expressions: Vec<Expression>,
    /// Row lengths for a semicolon-separated 2D argument. `None` is an
    /// ordinary one-dimensional curly argument group.
    pub rows: Option<Vec<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParenExpressionArgs {
    pub span: Span,
    pub expressions: Vec<Expression>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandExpressionTailPart {
    pub span: Span,
    pub chain: Chain,
    pub args: Vec<CurlyExpressionArgs>,
    pub optional: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandExpression {
    pub span: Span,
    pub chain: Chain,
    pub head_args: Vec<CurlyExpressionArgs>,
    pub tail: Vec<CommandExpressionTailPart>,
    pub paren_args: Vec<ParenExpressionArgs>,
    pub context: Option<CommandContext>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandContext {
    pub span: Span,
    pub kind: CommandContextKind,
    pub arguments: Vec<CommandContextArgument>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandContextKind {
    Using,
    Given,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandContextArgument {
    Assignment {
        span: Span,
        name: String,
        value: Expression,
    },
    Declaration(DeclarationStatement),
    Expression(Expression),
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuiltinCommandArgs {
    pub span: Span,
    pub arguments: Vec<BuiltinCommandArgument>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuiltinCommandArgument {
    Text(String),
    Declaration(DeclarationStatement),
    Expression(Expression),
    LabelRef(Label),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuiltinCommandTailPart {
    pub span: Span,
    pub chain: Chain,
    pub args: Vec<BuiltinCommandArgs>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuiltinCommandExpression {
    pub span: Span,
    pub chain: Chain,
    pub head_args: Vec<BuiltinCommandArgs>,
    pub tail: Vec<BuiltinCommandTailPart>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InfixCommand {
    pub span: Span,
    pub chain: Chain,
    pub head_args: Vec<CurlyExpressionArgs>,
    pub tail: Vec<CommandExpressionTailPart>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InfixSpec {
    pub span: Span,
    pub refinement: Option<InfixSpecExpressionRefinement>,
    pub chain: Chain,
    pub head_args: Vec<CurlyExpressionArgs>,
    pub tail: Vec<CommandExpressionTailPart>,
    pub predicate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InfixSpecExpressionRefinement {
    pub prefix_chain: Option<Chain>,
    pub parts: Vec<RefinedExpressionPart>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeExpression {
    Builtin {
        span: Span,
        chain: Chain,
    },
    Command(CommandExpression),
    RefinedCommand(RefinedCommandExpression),
    Tuple(TupleType),
    Set(SetType),
    Function(FunctionType),
    /// A bare type-parameter name used as a type, e.g. `T` in `x is T` where a
    /// `when: T is \\type` requirement declares `T` a type parameter.
    Parameter {
        span: Span,
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TupleType {
    pub span: Span,
    pub elements: Vec<FunctionTypeSpec>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetType {
    pub span: Span,
    pub element: SetTypeElement,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetTypeElement {
    Spec(FunctionTypeSpec),
    Tuple(TupleType),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionType {
    pub span: Span,
    pub inputs: Vec<FunctionTypeSpec>,
    pub output: FunctionTypeSpec,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionTypeSpec {
    pub span: Span,
    pub subject: String,
    pub kind: FunctionTypeSpecKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FunctionTypeSpecKind {
    Is(Box<TypeExpression>),
    Spec {
        operator: String,
        target: Box<Expression>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurlyHeadingArgs {
    pub span: Span,
    pub forms: Vec<FormOrDeclaration>,
    /// Optional trailing variadic parameter in this curly argument group.
    pub variadic: Option<VariadicParameter>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariadicParameter {
    pub span: Span,
    pub name: String,
    /// A shared length name (`n` in `x...n`).
    pub length: Option<String>,
    /// The optional bound index (`i` in `x[i_ := 1...n]`).
    pub index: Option<String>,
    /// The first index, restricted by the parser to 0 or 1.
    pub start: usize,
    /// Explicit start when bracketed (`0` or `1` in `x[0...n]`, `x[i_ := 1...n]`);
    /// `None` for unbracketed `x...` and `x...n`.
    pub explicit_start: Option<usize>,
    /// Present only for a two-dimensional variadic curly parameter.
    pub dimensions: Option<VariadicParameterDimensions>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariadicParameterDimensions {
    pub row_index: String,
    pub column_index: String,
    pub row_start: usize,
    pub column_start: usize,
    pub row_length: Option<String>,
    pub column_length: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParenHeadingArgs {
    pub span: Span,
    pub forms: Vec<FormOrDeclaration>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandHeaderTailPart {
    pub span: Span,
    pub chain: Chain,
    pub args: Vec<CurlyHeadingArgs>,
    pub optional: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandHeaderNode {
    pub span: Span,
    pub chain: Chain,
    pub head_args: Vec<CurlyHeadingArgs>,
    pub tail: Vec<CommandHeaderTailPart>,
    pub paren_args: Vec<ParenHeadingArgs>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InfixCommandHeader {
    pub span: Span,
    pub left: Option<FormOrDeclaration>,
    pub left_placeholder: bool,
    pub chain: Chain,
    pub head_args: Vec<CurlyHeadingArgs>,
    pub tail: Vec<CommandHeaderTailPart>,
    pub right: Option<FormOrDeclaration>,
    pub right_placeholder: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InfixSpecHeader {
    pub span: Span,
    pub left: FormOrDeclaration,
    pub refinement: Option<InfixSpecHeaderRefinement>,
    pub chain: Chain,
    pub head_args: Vec<CurlyHeadingArgs>,
    pub tail: Vec<CommandHeaderTailPart>,
    pub right: FormOrDeclaration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InfixSpecHeaderRefinement {
    pub prefix_chain: Option<Chain>,
    pub parts: Vec<RefinedHeaderPart>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefinedHeaderPart {
    pub span: Span,
    pub chain: Chain,
    pub tail: Vec<CommandHeaderTailPart>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefinedTail {
    Chain(Chain),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefinedCommandHeader {
    pub span: Span,
    pub prefix_chain: Option<Chain>,
    pub parts: Vec<RefinedHeaderPart>,
    pub refined_tail: RefinedTail,
    pub head_args: Vec<CurlyHeadingArgs>,
    pub tail: Vec<CommandHeaderTailPart>,
    pub paren_args: Vec<ParenHeadingArgs>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandHeader {
    Command(CommandHeaderNode),
    Infix(InfixCommandHeader),
    InfixSpec(InfixSpecHeader),
    Refined(RefinedCommandHeader),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefinedExpressionPart {
    pub span: Span,
    pub chain: Chain,
    pub tail: Vec<CommandExpressionTailPart>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefinedCommandExpression {
    pub span: Span,
    pub prefix_chain: Option<Chain>,
    pub parts: Vec<RefinedExpressionPart>,
    pub refined_tail: RefinedTail,
    pub head_args: Vec<CurlyExpressionArgs>,
    pub tail: Vec<CommandExpressionTailPart>,
    pub paren_args: Vec<ParenExpressionArgs>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expression {
    pub span: Span,
    pub kind: ExpressionKind,
}

impl Expression {
    pub fn new(span: Span, kind: ExpressionKind) -> Self {
        Self { span, kind }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpressionKind {
    Name(String),
    /// A bare operator used as a predicate subject, such as `*` in
    /// `* is? \function:on{X}:to{X}`.
    Operator(Operator),
    /// An inferred parameter written `X?` at a command argument position. The
    /// string is the bare name (no `?`). The first occurrence declares `X` into
    /// scope with the type its argument position requires; later uses are plain
    /// `Name`s.
    InferredName(String),
    /// A symbolic variadic slice such as `x...`, `x[1...n]`, or
    /// `x[1...i_...n]`.
    VariadicSlice(VariadicSlice),
    /// A pointwise assignment between a variadic slice and an expression.
    VariadicAssignment {
        target: VariadicSlice,
        value: Box<Expression>,
    },
    FunctionCall {
        name: String,
        arguments: Vec<Expression>,
    },
    FunctionNamedCall {
        name: String,
        elements: Vec<FunctionNamedExpressionElement>,
    },
    MemberCall {
        /// A command owner denotes direct `\object..field(args)` access; other
        /// owner expressions denote ordinary `value.field(args)` access.
        owner: Box<Expression>,
        name: String,
        arguments: Vec<Expression>,
    },
    MemberAccess {
        /// A command owner denotes direct `\object..field` access; other owner
        /// expressions denote ordinary `value.field` access.
        owner: Box<Expression>,
        name: String,
    },
    Tuple(Vec<TupleExpressionElement>),
    Set(SetExpression),
    Grouped {
        expression: Box<Expression>,
        dot_delimited: bool,
    },
    Labeled {
        expression: Box<Expression>,
        label: Label,
    },
    SubsetCall(SubsetCall),
    IndexedCall(IndexedCall),
    Command(CommandExpression),
    BuiltinCommand(BuiltinCommandExpression),
    InfixCommand {
        left: Box<Expression>,
        command: InfixCommand,
        right: Box<Expression>,
    },
    InfixSpecStatement {
        subjects: Vec<Expression>,
        spec: InfixSpec,
        right: Box<Expression>,
    },
    Prefix {
        operator: UnaryOperator,
        expression: Box<Expression>,
    },
    Postfix {
        expression: Box<Expression>,
        operator: Operator,
    },
    Binary {
        left: Box<Expression>,
        operator: BinaryOperator,
        right: Box<Expression>,
    },
    SpecStatement(SpecStatement),
    SpecPredicate {
        subjects: Vec<Expression>,
        operator: String,
        target: Box<Expression>,
    },
    /// A `"op"` spec statement whose right-hand side is an expression (typically a
    /// command such as `\reals`) rather than a bare `Name`. `SpecStatement` keeps
    /// its `String` name; this is its command-capable sibling.
    SpecStatementExpr {
        subject: Box<Expression>,
        operator: String,
        target: Box<Expression>,
    },
    /// A spec literal: a `\\specification` value with an anonymous `_` placeholder
    /// subject, e.g. `_ is \real` or `_ "in" \reals`. Distinct from
    /// `InferredName` (the `A?` inferred-parameter marker).
    SpecLiteral(SpecLiteral),
    /// Applies a specification to a subject: `x satisfies spec`. When `spec` is a
    /// concrete spec literal, substituting its `_` with `x` yields the condition
    /// (e.g. `x satisfies (_ is \real)` means `x is \real`).
    Satisfies {
        subject: Box<Expression>,
        spec: Box<Expression>,
    },
    /// A mapping literal (anonymous function value): `(x_ is \real) => x_ + 1`.
    /// `lhs` is the parameter binder — a parenthesized spec (`(x_ is \real)` /
    /// `(x_ "in" A)`) or a bare name whose spec is inferred from an `is`-type;
    /// `rhs` is the body.
    Mapping {
        lhs: Box<Expression>,
        rhs: Box<Expression>,
    },
    IsPredicate {
        subjects: Vec<Expression>,
        ty: TypeExpression,
    },
    IsNotPredicate {
        subjects: Vec<Expression>,
        ty: TypeExpression,
    },
    IsType {
        subject: Box<Expression>,
        ty: TypeExpression,
    },
    /// `\cmd@<value>` binds a nominal type `\cmd` to a literal value (set,
    /// mapping, tuple, or numeric literal).
    Coercion {
        ty: TypeExpression,
        value: Box<Expression>,
    },
    /// Explicit view expression: `x as \foo`, `x through \view`, or
    /// `x as \bar through \view`.
    ViewAs {
        expression: Box<Expression>,
        target: Option<TypeExpression>,
        through: Option<CommandExpression>,
    },
    MemberOf {
        subject: Box<Expression>,
        collection: Box<Expression>,
    },
    /// Freshness assertion: `<symbol> freshFor <target>`, where `<symbol>` is a
    /// `\\symbol` expression and `<target>` is a `\\symbolicForm` expression.
    FreshFor {
        symbol: Box<Expression>,
        target: Box<Expression>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariadicSlice {
    pub span: Span,
    pub name: String,
    /// Absent for `x...` and `x...n`; otherwise the slice start index (e.g. `0`, `1`, `2`, `k`).
    pub start: Option<String>,
    pub index: Option<String>,
    pub end: Option<String>,
    /// Present for a two-dimensional selection such as
    /// `x[a...i_...b, c...j_...d]`.
    pub dimensions: Option<VariadicSliceDimensions>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariadicSliceDimensions {
    pub rows: VariadicSliceAxis,
    pub columns: VariadicSliceAxis,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VariadicSliceAxis {
    All,
    Index(String),
    Range {
        start: String,
        index: Option<String>,
        end: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TupleExpressionElement {
    Expression(Expression),
    Operator(Operator),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetExpression {
    pub span: Span,
    pub target: SetTarget,
    pub specs: Vec<Expression>,
    pub predicate: Option<SetPredicate>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetPredicate {
    Expression(Box<Expression>),
    Definition {
        span: Span,
        target: SetTarget,
        value: Box<Expression>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetTarget {
    pub span: Span,
    pub kind: SetTargetKind,
}

impl SetTarget {
    pub fn new(span: Span, kind: SetTargetKind) -> Self {
        Self { span, kind }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetTargetKind {
    Name(String),
    PlaceholderForm(PlaceholderForm),
    /// A collection member produced by evaluating an arbitrary expression.
    /// `placeholders` records the `_`/`__` names bound by the collection.
    Expression {
        expression: Box<Expression>,
        placeholders: Vec<String>,
    },
    Alias {
        name: String,
        target: Box<SetTarget>,
    },
    Introduction {
        name: String,
        target: Box<SetTarget>,
    },
    Function {
        name: String,
        arguments: Vec<SetTarget>,
    },
    Tuple(Vec<SetTargetElement>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetTargetElement {
    Target(SetTarget),
    Operator(Operator),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionNamedExpressionElement {
    pub span: Span,
    pub lhs: FunctionNamedExpressionElementLhs,
    pub expression: Expression,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FunctionNamedExpressionElementLhs {
    Name(String),
    SubsetCall(SubsetCall),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub span: Span,
    pub parts: Vec<String>,
}

impl std::fmt::Display for Label {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.parts.join("."))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubsetCall {
    One {
        span: Span,
        target: String,
        first: String,
    },
    Two {
        span: Span,
        target: String,
        first: String,
        second: String,
    },
    Nested {
        span: Span,
        target: String,
        outer: String,
        inner_target: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedCall {
    pub span: Span,
    pub target: String,
    pub indices: Vec<Expression>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormOrDeclaration {
    pub span: Span,
    pub kind: FormOrDeclarationKind,
}

impl FormOrDeclaration {
    pub fn new(span: Span, kind: FormOrDeclarationKind) -> Self {
        Self { span, kind }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormOrDeclarationKind {
    Name(String),
    /// A parameter selected from a mapping declared in another command argument,
    /// such as `f.x_`, `f.u?_`, or `f.x_[i_[j_:=1...m]]`.
    MappingParameter {
        owner: String,
        selector: MappingParameterSelector,
    },
    FunctionDeclaration {
        name: Option<String>,
        form: FunctionForm,
    },
    TupleDeclaration {
        name: Option<String>,
        form: TupleForm,
    },
    SetDeclaration {
        name: Option<String>,
        form: SetForm,
    },
    InfixOperator {
        left: Placeholder,
        operator: Operator,
        right: Placeholder,
    },
    PrefixOperator {
        operator: Operator,
        placeholder: Placeholder,
    },
    PostfixOperator {
        placeholder: Placeholder,
        operator: Operator,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionForm {
    pub span: Span,
    pub name: String,
    pub magnetic_placeholder: Option<MagneticPlaceholder>,
    pub placeholders: Vec<Placeholder>,
    /// A variadic mapping input such as `x_...`, `x_[i := 1...n]`, or the
    /// tuple-valued `x__[i := 1...n]`. Distinct from the legacy `x__` form.
    pub variadic_parameter: Option<FunctionVariadicParameter>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionVariadicRange {
    pub index: String,
    pub start: usize,
    pub length: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionVariadicParameter {
    pub span: Span,
    pub name: String,
    pub tuple: bool,
    /// Present for ranged forms such as `x_[i := 1...n]`; `None` for unbounded `x_...`.
    pub range: Option<FunctionVariadicRange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MappingParameterSelector {
    /// A specifically named input of the owner mapping (`f.x_`).
    Exact { span: Span, name: String },
    /// Any one input, bound locally under a fresh name (`f.u?_`).
    Arbitrary { span: Span, name: String },
    /// A variadic subset of a ranged input (`f.x_[i_[j_:=1...m]]`).
    Variadic {
        span: Span,
        name: String,
        outer_index: String,
        subset_index: String,
        start: usize,
        length: String,
    },
}

impl MappingParameterSelector {
    pub fn name(&self) -> &str {
        match self {
            Self::Exact { name, .. }
            | Self::Arbitrary { name, .. }
            | Self::Variadic { name, .. } => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TupleForm {
    pub span: Span,
    pub elements: Vec<TupleFormElement>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TupleFormElement {
    Form(FormOrDeclaration),
    Operator(Operator),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetForm {
    pub span: Span,
    pub target: SetTarget,
    pub has_condition_placeholder: bool,
    pub variadic_tuple_target: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placeholder {
    pub span: Span,
    pub name: String,
}

impl Placeholder {
    pub fn new(span: Span, name: impl Into<String>) -> Self {
        Self {
            span,
            name: name.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MagneticPlaceholder {
    pub span: Span,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceholderForm {
    pub span: Span,
    pub kind: PlaceholderFormKind,
}

impl PlaceholderForm {
    pub fn new(span: Span, kind: PlaceholderFormKind) -> Self {
        Self { span, kind }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaceholderFormKind {
    Placeholder(Placeholder),
    Variadic(FunctionVariadicParameter),
    Function {
        placeholder: Placeholder,
        arguments: Vec<Placeholder>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operator {
    pub span: Span,
    pub text: String,
    pub kind: NamedOperatorKind,
}

impl Operator {
    pub fn new(span: Span, text: impl Into<String>) -> Self {
        Self {
            span,
            text: text.into(),
            kind: NamedOperatorKind::Plain,
        }
    }

    pub fn with_kind(span: Span, text: impl Into<String>, kind: NamedOperatorKind) -> Self {
        Self {
            span,
            text: text.into(),
            kind,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnaryOperator {
    Arithmetic(Operator),
    Named(Operator),
}

impl UnaryOperator {
    pub fn span(&self) -> Span {
        match self {
            Self::Arithmetic(operator) | Self::Named(operator) => operator.span,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BinaryOperator {
    Equality(Operator),
    Special(Operator),
    Add(Operator),
    Subtract(Operator),
    Multiply(Operator),
    Divide(Operator),
    Power(Operator),
    Named(NamedOperator),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedOperator {
    pub span: Span,
    pub name: String,
    pub kind: NamedOperatorKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NamedOperatorKind {
    Plain,
    LeftColon,
    RightColon,
    BothColon,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecStatement {
    pub span: Span,
    pub subject: Box<Expression>,
    pub operator: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecLiteral {
    pub span: Span,
    pub form: SpecLiteralForm,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpecLiteralForm {
    /// `_ is <type>`
    Is(TypeExpression),
    /// `_ "op" <target>` where the target may be a name or a command.
    Spec {
        operator: String,
        target: Box<Expression>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecSubject {
    pub span: Span,
    pub kind: SpecSubjectKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpecSubjectKind {
    Form(FormOrDeclaration),
    Operator(Operator),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsSubject {
    pub span: Span,
    pub kind: IsSubjectKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IsSubjectForm {
    Form(FormOrDeclaration),
    PlaceholderForm(PlaceholderForm),
    Variadic(VariadicParameter),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IsSubjectKind {
    Forms(Vec<IsSubjectForm>),
    Operator(Operator),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsStatement {
    pub span: Span,
    pub subject: IsSubject,
    pub ty: TypeExpression,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubjectSpecStatement {
    pub span: Span,
    pub subject: SpecSubject,
    pub operator: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IsOrSpec {
    Is(IsStatement),
    Spec(SubjectSpecStatement),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IsOrRefinedStatementSpec {
    Is(IsStatement),
    Spec(SubjectSpecStatement),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclarationStatement {
    pub span: Span,
    /// Optional label applied to a grouped statement/specification wrapper
    /// (`(. ... .)[:label:]`). Keeping it on the declaration makes
    /// `(. ... .)[:label:]` valid in every declaration-bearing context,
    /// rather than only in structural sections with bespoke parsing.
    pub label: Option<Label>,
    pub subject: IsSubject,
    pub expansion: Option<IsSubject>,
    pub definition: Option<Expression>,
    pub relation: Option<DeclarationRelation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeclarationRelation {
    Is(TypeExpression),
    Spec {
        operator: String,
        target: Box<Expression>,
    },
    InfixSpec {
        spec: InfixSpec,
        target: Box<Expression>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsViaStatement {
    pub span: Span,
    pub is_statement: IsStatement,
    pub via: FormOrDeclaration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceholderSpecStatement {
    pub span: Span,
    pub placeholder_form: PlaceholderForm,
    pub operator: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpressionBinding {
    pub span: Span,
    pub left: Expression,
    pub right: Expression,
}

/// An anonymous binary operator or relation pattern using pure `_` operand
/// slots, used in `Appendix: . properties:` (`for:`, `converseOf:`, `strictOf:`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnonymousBinaryPattern {
    /// `_ + _`, `_ * _`, `_ <= _`, `_ < _`, `_ |op| _`, `_ :+ _`, etc.
    BinaryOperator(BinaryOperator),
    /// `_ \.real.gt./ _` or `_ \.cmd:using{X}./ _`.
    InfixCommand(InfixCommand),
    /// `_ \:subset:/ _` or `_ \:subset?:/ _`.
    InfixSpec(InfixSpec),
    /// `_ "in" _` or `_ "in"? _`.
    QuotedSpec { operator: String, is_predicate: bool },
    /// `\divides{_, _}` (prefix binary command with exactly two `_` operands).
    PrefixCommand(CommandExpression),
    /// `f(_, _)` (local binary function call with exactly two `_` operands).
    FunctionCall(String),
}
