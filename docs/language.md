# MathLingua Language Guide

This is the human-facing guide to the MathLingua language implemented in this
repository. It explains how authors write `.mlg` files, how the structural and
formulation layers fit together, and what semantic checks the current
implementation performs.

For a tour of the language by example, read
[`goldens/examples/`](../goldens/examples): a complete collection showing every
top-level item and the different ways each can be written. It checks cleanly, and
a test keeps it that way, so nothing in it can drift from the implementation.

For quick syntax lookups and exact parser-level details, keep these references nearby:

- [Cheat sheet](cheatsheet.md) is a concise high-level reference of language constructs.
- [Structural syntax](structural_syntax.md) describes line structure, groups,
  sections, and clause groups.
- [Formulation syntax](formulation_syntax.md) describes expressions, forms,
  declarations, command headers, statement helpers, and aliases.

Those files are the precise syntax references. This file is the readable map of
the same territory.

## The Two Layers

A MathLingua source file has two syntax layers.

1. The structural layer is line-oriented. It recognizes groups such as
   `Declares`, `Theorem`, `Appendix`, and `forAll`.
2. The formulation layer is expression-oriented. It recognizes mathematical
   forms such as `f(x_)`, `x "in" A`, `\function:on{A}:to{B}`,
   `(_ "in" A) -> (_ "in" B)`, and `G is \set via X`.

Most source lines are first parsed structurally. Whenever a section expects a
formula, command, alias, or header, the structural parser delegates that text to
one of the formulation parsers.

## File Shape

An `.mlg` document is a sequence of groups. A group may have a heading line in
square brackets, followed by one or more sections.

```text
[\function:on{A}:to{B}]
Declares: f(x__)
when:
. A, B is \set
Appendix:
. called: "function from $A?$ to $B?$"
```

Headings identify local labels, commands, people, or resources depending on the
group kind. The first section label, not the heading, determines the structural
group kind.

Section labels are case-sensitive and order-sensitive. Optional sections may be
omitted, but if present they must appear in the order defined for that group.
For example, `using:` must come before `when:`, and `Requires:` and `Enables:`
must come before `Appendix:` in definition groups.

Lines whose trimmed text starts with `--` are comments. At the top level, blank
lines and comments are skipped before the next group; inside a group or section,
comments are skipped but blank lines terminate the current block.

## Lines, Sections, and Arguments

A section has one of these shapes:

```text
name:
name: inline argument
```

Additional arguments are written on following lines indented under the section.
The dot form:

```text
. x is \set
```

is treated as an argument line at an indent two spaces deeper than the current
line. It is the preferred style for repeated arguments.

Text arguments must be quoted:

```text
Title: "Algebra"
```

Text may also use triple quotes (`"""..."""`), including multiline prose and
unescaped double quotes inside. For ordinary double-quoted text, the parser
removes the delimiters and turns `\"` into a literal `"`. Other backslashes stay
literal, preserving LaTeX and double-backslash builtins. Triple-quoted text
preserves its contents without unescaping.

A non-text argument line starts a nested structural group when it is a heading
or when its first colon follows a section-label-shaped prefix. Formulation
delimiters such as `:=`, `:->`, `:=>`, and `:~>` are excluded from that
structural-colon rule, and command tails such as `\function:on{X}:to{Y}` remain
formulations because the prefix before the colon is not a section label.

Multiline formulations are started only by a line whose entire text is one of
`(`, `[`, `{`, or `(.`, and ended by the matching `)`, `]`, `}`, or `.)` at the
same indent.

Single-quoted formulations are not accepted.

## Names and Placeholders

Normal names are either identifier-like names or stropped symbolic names.

```text
x
x_1
X'
x'_a'
123
`*`
`*+`
`*'`
```

Identifier-like names must start with an ASCII letter or digit and may contain
internal underscores. They may also carry **prime marks** — one or more trailing
`'` after an alphanumeric — so a name may end in a prime (`X'`, `X''`, `e'`),
including on a subscript (`x'_a'`). Symbolic operator names are a run of operator
characters from `-~!#%^&*\+=|<>/`, optionally carrying trailing primes (`*'`,
`*''`) and/or a `_`-prefixed subscript (`*_1`, `+_i`, `<=_max`, `*'_a`) so
operators can be primed and indexed. Prime marks render as LaTeX primes (`X'` as
$X'$, `x'_a'` as $x'_{a'}$). Stropped symbolic names wrap an operator name in
backticks: `` `*` `` is the operator `*` referred
to by name, so where `*` is bound (e.g. a magma's operation) `` `*` `` resolves as
that operator's value — passable as an argument and invocable in function form as
`` `*`(a, b) ``. It renders as the operator itself, without the backticks
(`` `*` `` renders as $*$, `` `*'` `` as $*'$).

Placeholders end in `_`, and magnetic placeholders end in `__`.

```text
x_
value_
x__
```

Placeholders are used in forms and declarations. Magnetic placeholders are used
for function-like forms that bind one placeholder with special rendering
behavior, such as `f(x__)`.

The exact spellings `is`, `is?`, `via`, `memberOf`, and `satisfies` are
reserved by the lexer-driven formulation parser. The former `is_not?` predicate
is not supported; write `\\not{x is? \set}` for a negated type predicate.

## Forms and Declarations

Forms describe the syntactic shape of mathematical objects. Declarations may
name those forms.

```text
x
f(x_)
g ::= f(x_, y_)
G ::= g(x_) ::= y_
(x_, y_)
pt ::= (x_, y_)
{x_ : ...}
set ::= {x_ : ...}
x_ |plus| y_
neg| x_
x_ |prime
```

Function forms support either one magnetic placeholder or one or more ordinary
placeholders. They may instead declare a ranged variadic input:

```text
f(x_[i_ := 1...n])
f(x__[i_ := 1...n])
```

`x_` spreads the mapping inputs, while `x__` records that the variadic inputs
are treated as a tuple. The ranged input must be the mapping's only parameter,
must bind an index and a length name, and must start at 0 or 1. Mixed magnetic
and ordinary placeholders are not accepted.

Tuple forms require at least two elements. One-element tuples are not currently
supported.

Set forms contain a placeholder form, such as `{x_ : ...}` or `{x_(i_) : ...}`.

When a declaration is used in a defining context, the declared names become
available to later checks. For example, `G ::= (X, *, e)` declares `G`, `X`, `*`,
and `e`. A function alias such as `G ::= g(x_)` declares both `G` and `g`;
`G ::= g(x_) ::= y_` additionally declares the output placeholder `y_`. The
alias and mapping name denote the same mapping. An operator form declares its
operator symbol as well as its
placeholders — `x_ * y_` declares `*`, `x_`, and `y_` — so a later use like
`a * b` resolves as the application `*(a, b)`.

## Expressions

Expressions cover ordinary mathematical formulas.

```text
x + y
f(x, y)
f[| key := x, value := y |]
f[|x1?_ := 1, x2?_ := 2, ... := 0|]
(x, y)
{x_ : x_ "in" A | x_ = y}
F[A]
\function:on{A}:to{B}(x)
x is? \set
\set is? \\type
```

### Double-backslash builtins

Double-backslash names are reserved for language-provided behavior. The
supported spellings are case-sensitive and fall into three families:

- Builtin types: `\\type`, `\\statement`, `\\expression`,
  `\\specification`, and `\\anything`.
- Builtin statement commands: `\\not`, `\\and`, `\\allOf`, `\\or`,
  `\\anyOf`, `\\oneOf`, `\\exists`, `\\existsUnique`, `\\forAll`, `\\if`,
  `\\have`, `\\let`, and `\\piecewise`.
- Variadic expression commands: `\\map`, `\\leftReduce`, and
  `\\rightReduce`.

There is also one builtin capability target, `\\abstract`. It is not a type;
it marks the abstract target of a `:->` or `:<->:` specification capability.

The type meanings are:

- `\\type` classifies command references declared by top-level `Declares:`
  items.
- `\\statement`, `\\expression`, and `\\specification` classify those
  formulation categories.
- `\\anything` accepts an otherwise unconstrained value and establishes no
  more specific type information.

The grammar currently parses an arbitrary double-backslash chain in a builtin
type or capability-target position. That permissive parsing does not make the
name a supported builtin: only the names above have defined builtin behavior.
Unknown builtin statement or variadic commands are semantic errors. The former
`\\given`, `\\opaque`, `\\coercion`, and `\\encoding` spellings are not
supported.

A named mapping call accepts `:=` for arguments.
The catch-all slot `... := value` supplies the value for parameters not named by
an earlier element. A call may also name a ranged subset, for example
`f[|x_[i_[1...m]] := 1, ... := 0|]`. Omitting the catch-all represents a partial
application, such as `f[|x1?_ := 1|]`. The call renders as a vertical bar with
subscripts (`\left. f \right |_{x := a, y := b}`).

The expression precedence, from lowest to highest, is:

1. function literal `=>` (right-associative)
2. spec and predicate forms (`is`, `is?`, quoted `"op"` specs, infix specs
   `\:...:/`, `memberOf`, `satisfies`, spec literals)
3. infix commands `\.name./`
4. equality (`=`, `!=`) and special binary operators
5. addition and subtraction
6. multiplication and division
7. powers
8. named operators (`|op|`, member-path `|M.*|`)
9. unary prefix (`+`, `-`, prefix named operators)
10. postfix named operators (`x |f`)
11. atoms

Note that infix commands (level 3) bind **looser** than arithmetic, while named
operators (level 8) bind **tighter** — they are not the same level. Powers
associate to the right; the arithmetic and named-operator levels associate to
the left, so `a |f| b |g| c` is a left-associated chain.

Indexed expressions support the three name-only subset forms (`x[i]`, `x[i, j]`,
`x[i[j]]`) as well as one- or two-dimensional indexed calls with arbitrary
expression indices when the target is a plain name (such as `x[i + 1]` or
`A[i + 1, j - 1]`).

Expression labels are written after grouped expressions (using `[:...:]`), as
a `[label]` heading on a group, or as a `[label]: ` prefix on a single-line `. ` argument.
Each section of code can have at most one label (chained labels `[:a:][:b:]` and multi-labels
`[:a, b:]` are not supported):

```text
(x + y)[:sum:]
(. x + y .)[:normalized:]
. [sum]: x + y = y + x
```

To refer to a label `abc` (for example in `Appendix:` `. justification:`, `Appendix:` `. references:`, or prose),
use `(:abc:)` (or `(:l1, l2:)`).

## Commands and Signatures

Commands begin with `\` and are the main way the language names mathematical
concepts.

```text
\set
\function:on{A}:to{B}
\relation:from{A}:to{B}(x, y)
```

A command signature is the command shape with concrete arguments removed. Both
`\function:on{A}:to{B}` and `\function:on{X}:to{Y}` have the signature
`\function:on:to`.

Argument-group counts are tracked as the command's required shape, but they do
not disambiguate definitions. Two definitions with the same signature and
different argument counts are still duplicate command signatures. The one
exception is a mapping-parameter header, whose mapping arity and selected
parameter positions form a specialized signature as described below.

Curly argument groups are required where the command definition expects them.
Trailing parenthesized groups are invocation groups. If a definition includes
only trailing parenthesized groups beyond the actual use, the use may omit those
groups.

For example, a definition heading:

```text
[\some.function{A}(x, y)]
```

may be referenced as either:

```text
\some.function{A}
\some.function{A}(x, y)
```

Callable headings may use placeholder spelling for their trailing parameters,
matching function declarations. Thus `[\natural.succ(n_)]` declares the same
one-argument command shape as a trailing `(n)` group while making the parameter
role explicit in the source.

Infix command headings accept the same placeholder spelling for their operands.
For example, `[n_ \.natural.+./ m_]` binds `n` and `m` as the two parameters of
the infix command, just as `[\sin(x_)]` binds `x` for a callable command.

Every command tail such as `:to` or `:from` must include at least one curly
argument group.

### Numeric literal and index types

A collection configures the fallback types of numeric spellings with one
top-level `Specify:` group:

```text
Specify:
. decimal:
  is: \real
. zeroOrPositiveInt:
  is: \whole
. positiveInt:
  is: \natural
. int:
  is: \integer
```

The four `is:` values are ordinary type expressions and must name nominal or
built-in types. They classify decimal literals such as `1.2`, zero, positive
integer literals, and negative integer literals respectively. Numeric text is
still resolved through the current lexical scopes first. An explicit local
declaration or fact for a numeric spelling therefore takes precedence; the
corresponding `Specify:` type is consulted only after scope and derived-fact
lookup fail.

The same configuration determines variadic index types. In
`x[i_ := 1...n]`, both `i` and `n` have the `positiveInt` type. In
`x[i_ := 0...n]`, they have the `zeroOrPositiveInt` type. Plain `x...` and
`x...n` are one-based and use `positiveInt`. Consequently an index can be any
ordinary expression whose result has the configured type, not only a bare
name: for example `x[i * j]` is valid when the multiplication result has the
configured `positiveInt` type. Two-dimensional variadics apply the same rule to
both axes and their bounds.

### Variadic command arguments

Only curly argument groups can be variadic. A variadic group occupies the whole
`{...}` group and accepts one or more expressions:

```text
x...
x...n
x[i_ := 0...]
x[i_ := 1...]
x[i_ := 0...n]
x[i_ := 1...n]
```

The plain `x...` form does not name the length. `x...n` names the length without
binding an index. The bracketed forms bind an index and explicitly choose zero-
or one-based indexing; no other starting index is accepted. This is separate
from a magnetic `x__` parameter in parentheses: magnetic parameters collect
arguments into one tuple, while curly variadic parameters spread one or more
arguments through the command.

Reusing a length name constrains groups to the same number of arguments:

```text
-- equal lengths
[\dot.product:of{x...n}:with{y...n}]

-- independent lengths
[\bipartite.graph:left{x...n}:right{y...m}]
```

Elements are referenced with indexed syntax such as `x[0]`, `x[1]`, `x[i_]`,
or `x[i * j]`.
The supported slice forms are:

```text
x...
x[0...n]
x[1...n]
x[0...i_...n]
x[1...i_...n]
```

A slice broadcasts when it is the left operand of `:=`, `=`, `!=`, `is`, `is?`,
or a quoted specification operator (including its predicate form). A slice may
also appear on the right of `:=`, `=`, or `!=`; paired slices must spell exactly
the same start, binder, and end. In a clause list, the broadcast produces one
clause per element, so `. x[1...n] = 0` inside `anyOf:` means one alternative
for every indexed `x`.

The variadic mapping builtin maps aligned slices pointwise:

```text
\\map{x[1...i_...n]}:to{x[i_] + 1}
\\map{x[1...i_...n], y[1...i_...n]}:to{x[i_] + y[i_] + 1}
```

All input slices must have exactly the same range spelling; multiple slices are
zipped rather than combined as a Cartesian product. The result expression may
use the bound index.

The reduction builtins accept a binary operator and one slice:

```text
\\leftReduce{`+`}:on{x[1...n]}
\\rightReduce{`+`}:on{x[1...i_...n]}
```

They select left and right association respectively and both render with an
ellipsis, such as `x_1 + ... + x_n`. A bound slice also displays its middle term,
such as `x_1 + ... + x_i + ... + x_n`.

Variadic parameters and slices use the corresponding symbolic rendering. In
particular, `x...` renders as `x_1, ..., x_.`, while
`x[1...i_...n]` renders as `x_1, ..., x_i, ..., x_n` (and a zero-based range
starts with `x_0`).

#### Two-dimensional variadic curly arguments

A curly argument group may instead declare a rectangular two-dimensional
variadic parameter. No other argument delimiter supports the 2D form. Both
indices use the same zero- or one-based origin, and the row and column bounds
may be named or omitted:

```text
x[(i_, j_) := (1,1)...(m,n)]
x[(i_, j_) := (0,0)...(m,n)]
x[(i_, j_) := (1,1)...]
x[(i_, j_) := (0,0)...]
```

For example, `\matrix{a[(i_, j_) := (1,1)...(m,n)]}` accepts a
semicolon-separated rectangular argument:

```text
\matrix{a_11, a_12, a_13;
        a_21, a_22, a_23;
        a_31, a_32, a_33}
```

Commas separate columns and semicolons separate rows. Every row must have the
same nonzero number of entries, and a flat comma-separated argument does not
match a 2D parameter. When present, `m` and `n` receive the row and column
counts. An element is referenced as `x[i,j]`.

A 2D selection gives each axis independently as a single index, a range, or
`...` for the whole axis:

```text
x[a...i_...b, c...j_...d]
x[a...b, c...d]
x[a...b, ...]       x[..., c...d]
x[..., ...]
x[a, ...]           x[..., c]
x[a, c...d]         x[a...b, c]
```

At least one axis must be a range or `...`; `x[a,c]` is the ordinary single
element. A 2D slice broadcasts under the same assignment, equality, inequality,
type, predicate, and quoted-specification relations as a 1D slice. Thus
`x[a...b, c...d] is \real` and `x[a...b, c...d] = 1` apply to every
selected `x[i,j]`. Paired 2D slices must use exactly the same two axis
selections.

In a command's `when:` section, `x is T` constrains the variadic value as a
whole. To constrain its cells directly, write `x[..., ...] is T`; the checker
instantiates that requirement once for every supplied matrix element. The
indexed form `x[i,j] is T` provides the same per-cell constraint while making
the bound row and column indices available to the definition.

### Mapping parameters and specialized signatures

A command heading can select parameters from a mapping declared in another
curly argument group. An exact selector uses the mapping's declared parameter
name:

```text
[\integral{f(x_, y_)}:d{f.x_}]
[\integral{f(x_, y_)}:d{f.y_}]
```

These headings distinguish integration over the first and second parameters.
An arbitrary selector has `?` before its trailing `_` and introduces a fresh
local selector name:

```text
[\integral{f(x_, y_)}:d{f.u?_}]
[\integral{f(x_, y_)}:d{f.u?_, f.v?_}]
```

Here `u` and `v` can match any parameters of `f`. An arbitrary selector name
must not duplicate a declared parameter name: `f.x?_` is invalid when the
mapping is `f(x_, y_)`; use exact `f.x_` or choose a fresh name.

A ranged variadic mapping supports either a fixed number of arbitrary selected
parameters or a variadic subset:

```text
[\integral{f(x_[i_:=1...n])}:d{f.x1?_, f.x2?_}]
[\integral{f(x_[i_:=1...n])}:d{f.x_[i_[j_:=1...m]]}]
```

The second selector denotes the subset
`x_[i_[1]], x_[i_[2]], ..., x_[i_[m]]`. Its outer name and index must match the
associated ranged mapping parameter.

At a use site the mapping parameters must be written explicitly. Command
mapping-literal sugar binds them for the selector group:

```text
\integral[x_, y_ is \real]{x_^2 + y_^2}:d{x_}
\integral[x_, y_, z_ is \real]{x_^2 + y_^2 + z_^2}:d{x_, y_}
```

Every selected value must be one of those bound parameters, so replacing `x_`
with an unrelated `c` is an error. A header using mapping-parameter selectors
must obey all of these rules:

- selectors occur in exactly one curly argument group;
- every value in that group is a mapping-parameter selector and uses an owner
  such as `f.`;
- all selectors in the group have the same owner;
- exactly one other curly group declares that owner with explicit parameters;
- mapping-parameter selectors are currently supported only by ordinary command
  headings, not infix or refined headings.

A selector is already bound through its associated mapping form, so it does not
require a separate `when:` entry. The mapping owner may still require one (for
example, `when: f is \function`), and a selector may appear in `when:` when an
additional refinement is useful, but omission of that selector entry is valid.

In an `Appendix:` `. written:` template for one of these headings, the mapping
owner placeholder denotes the mapping body rather than the entire anonymous
mapping, and selector placeholders denote the parameters chosen at the use
site. For example, `written: "\frac{d}{d x_?} f?"` renders
`\d[x_, y_ is \natural]{x_ + y_}:d{x_}` as `\frac{d}{d x} x + y`.

Such a heading has both a specialized and a general signature. Exact positions
are encoded as `#1`, `#2`, and so on, arbitrary positions as `#?`, and a
variadic subset as `#*`:

```text
Heading                                      Specialized signature
\integral{f(x_, y_)}:d{f.x_}                \integral{_(2)}:d{#1}
\integral{f(x_, y_)}:d{f.y_}                \integral{_(2)}:d{#2}
\integral{f(x_, y_)}:d{f.u?_, f.v?_}        \integral{_(2)}:d{#?, #?}
\integral{f(x_[i_:=1...n])}:d{f.x1?_, f.x2?_}
                                             \integral{_(*)}:d{#?, #?}
\integral{f(x_[i_:=1...n])}:d{f.x_[i_[j_:=1...m]]}
                                             \integral{_(*)}:d{#*}
```

All five have the general signature `\integral:d`. Specialized signatures must
be unique, while several definitions may share a general signature. Resolution
first prefers a matching fixed mapping arity over `_(*)`, then exact selected
positions in their written order over `#?`, and finally `#*`. If two candidates
are equally specific, the invocation is ambiguous and is rejected.

In command declaration headings, a tail may be written with `:?` to make that
tail optional at reference sites:

```text
[\function:on{A}:?to{B}]
```

This declares both `\function:on` and `\function:on:to`. Multiple optional
tails may be independently omitted as long as the remaining tails keep the order
from the heading, so `[\norm:?on{V}:?with{p}]` accepts `\norm`,
`\norm:on`, `\norm:with`, and `\norm:on:with`, but not `\norm:with:on`.
In command expressions, ordinary calls use plain `:on` or `:with` for the
optional parts they include; a `:?` tail in a command expression is treated as a
conditional optional tail active only when its argument names are in scope.

Infix commands use `\.` and `./`:

```text
x \.divides./ y
[X \.set.=./ Y]
```

Refined commands use `::` and a parenthesized refinement list:

```text
\(continuous, bounded)::function:on{A}:to{B}
[\(continuous)::function:on{A}:to{B}]
```

The expression parser does not accept refined command expressions as ordinary
expressions. Refined command expressions are accepted in statement contexts that
use the refined statement parser, such as theorem `given:` sections.

## Statement Forms

Several section types use statement-like formulation parsers rather than the
general expression parser.

An `is` statement has this shape:

```text
x is \set
f(x_) is \function:on{A}:to{B}
x_, y_ is \set
```

The helper parser for `is` statements requires spaces around ` is `. The
right-hand side can be an ordinary command type expression or a supported
built-in type expression. Expression-level `is?` accepts command, refined-command,
and supported built-in type predicates; the helper parser differs mainly in its
subject syntax and in the refined-command variant used by theorem-style `given:`
sections.

A spec statement uses a quoted operator:

```text
x "in" A
x "less than" y
```

In expression parsing, quoted operators must be identifier-like quoted names,
such as `"in"`. In statement helper parsing, quoted operator text is scanned
raw at top level and may contain spaces or punctuation.

An `is via` statement records a subtype or extension view:

```text
G is \set via X
X, Y is \set via (X, Y)
```

The left side must be an `is` statement. The right side after `via` may be any
form or declaration.

### Other Statement And Expression Forms

- **Infix specification commands** are written `<a> \:name:/ <b>` (with the
  predicate form `\:name?:/`). They are the specification-level analogue of the
  infix command `\.name./` and are declared by an infix-spec `Declares:` header
  `[A \:subset:/ B]`.
- **Function literals** are anonymous functions written with `=>`:
  `(x_ is \real) => x_ + 1`.
- **Spec literals** are `\\specification` values written with an anonymous `_`
  subject — `_ is \set`, `_ "in" X` — and are instantiated by a `satisfies:`
  clause.
- **Inferred parameters** are written `X?` (in command arguments, infix-spec
  targets/tails such as `A \:subset:/ U?`, and quoted-spec targets such as
  `x "in" U?`): the first occurrence introduces `X` as an implicit hole unified
  from context requirements; later uses are the plain name.
- **`memberOf`** (`x memberOf X`) is the builtin collection-membership form,
  and **`satisfies`** applies a spec literal to a subject.
- A command may carry a **context suffix** `#using{...}` or `#given{...}`
  supplying that command's `using:`/`given:` values inline.

## Top-Level Groups

These groups may appear at the top level of a document.

Each entry below gives the group, the kind of heading it takes (in
parentheses), and its purpose.

- **`Title`** (no heading) — document title text.
- **`SectionTitle`** (no heading) — first-level prose heading.
- **`SubsectionTitle`** (no heading) — second-level prose heading.
- **`Text`** (no heading) — a prose block (Markdown with embedded LaTeX).
- **`Writing`** (no heading) — collection-wide writing aliases (`:~>`); at most
  one per collection.
- **`Disambiguates`** (operator/function form heading) — global resolution of an
  ambiguous operator or function into typed branches.
- **`Declares`** (command heading) — declares a mathematical form or type-like
  interface, including the type it extends and the properties it satisfies.
- **`Defines`** (command heading) — defines a typed or specified value; marked
  `abstractly:` it leaves parts of that value for a `Realizes` to supply.
- **`Realizes`** (command heading) — a concrete realization of a `Defines`
  marked `abstractly:`.
- **`Refines`** (refined command or refined spec-infix heading) — defines a
  refined command in terms of another command.
- **`States`** (command heading) — defines a named statement with a `that:`
  body.
- **`Axiom`** (optional command heading) — theorem-like assertion.
- **`Theorem`** (optional command heading) — theorem-like assertion.
- **`Example`** (optional command heading) — an ordered mixture of mathematical
  clauses and quoted explanatory prose.
- **`Conjecture`** (optional command heading) — theorem-shaped assertion that
  is not claimed to have a proof.
- **`Person`** (author heading) — person metadata.
- **`Resource`** (resource heading) — bibliography or web metadata.
- **`Specify`** (no heading) — numeric-domain specification metadata.
- **`Relation`** (no heading) — an undirected relationship between two concepts,
  topics, or definitions (`between:`/`and:`), or a directed relationship from
  one to another (`from:`/`to:`), with quoted `"#topic"`/`"\signature"`
  references.
- **`Equivalent`** (command heading) — interchangeable commands under a shared
  name (`to:`).
- **`Topic`** (topic heading) — names a documentation topic (`#some.name`);
  optional `within:` parent and `Related:` links (quoted
  `"#topic"`/`"\signature"` references).

### MathLingua in prose text

Any prose text value may embed MathLingua formulations. `{. ... .}` renders the
enclosed formulation as inline Markdown math (`$...$`), while `{{. ... .}}`
renders it as display math (`$$...$$`). An immediately following relation
modifier changes the wording used for that fragment:

```text
Let {.x is \natural.}[is="be a"] number.
Choose {.x "in" X.}["in"="from"].
```

To reference an axiom, conjecture, or theorem, use `{: ... :}`. The content
between `{: ... :}` must be a bare command `\name` referencing a defined
`Axiom:`, `Conjecture:`, or `Theorem:`. Axioms, conjectures, and theorems
cannot be referenced or used inside `{. ... .}` or `{{. ... .}}`.

```text
By {: \pythagorean.theorem :}, it follows that {{. a^2 + b^2 = c^2 .}}.
```

Named `<<name>>` and `<</name>>` markers create lexical scopes. The markers must
be balanced and properly nested, and are omitted from the rendered Markdown.
Scopes may nest; variables introduced on the left of `is`, a quoted operator,
or `:=` remain known to later embedded formulations until their scope closes.
Each embedded formulation is parsed and type-checked like ordinary MathLingua.

A prose value also inherits the symbols known at its position in the enclosing
item. For example, a theorem's proof text knows its heading parameters and
`given:`/`where:` introductions, but it does not know a variable bound only
inside an existential conclusion in `then:`.

```text
<<forall>>
For all {.a, b is \function:on{A?}:to{B?}.},
  <<exists>>there exists {.x is \real.}.<</exists>>
<</forall>>
```

Groups with command headings introduce command signatures: `Declares`,
`Defines`, `Realizes`, `Refines`, `States`, `Equivalent`, and named `Axiom`,
`Theorem`, `Conjecture`, and `Example` groups. Duplicate signatures are rejected
across all of these definition kinds.

`Declares`, `Defines`, `Realizes`, and `States` must include a `called:` **or**
`written:` item directly inside their `Appendix:` section. `Refines` must instead
include an `adjective:` item (and its `Appendix:` rejects `called:`). Theorem-like
groups (`Axiom`, `Theorem`, `Conjecture`) may have documentation in `Appendix:`
but require no such item.

## Definition Groups

`Declares` introduces the mathematical form or type-like interface associated
with a command. Its target may name the type it extends with an `is` relation.

```text
[\set]
Declares: X
Appendix:
. called: "set"
```

Optional sections, in order:

```text
using:
when:
assuming:
extends:
specifies:
satisfies:
Requires:
Enables:
Appendix:
. called: / . written: / . description: / . overview: / . related: / . discoverer: / . writing: ... as:
. justification:
. aliases:
. writing:
. references:
. metadata:
```

(`Declares`, `Defines`, `Realizes`, and `Refines` each have a `specifies:`
section, with different rules for what its items may say — see below.)

A `Declares:` `specifies:` section normally gives type or specification facts
for the target's parts. It may also bind a part to an already-known value with
`:=`. Such assignments participate in later capability reduction, so a
capability stated in terms of the local part follows the assigned value. A
`Defines:` or `Realizes:` `specifies:` assignment supplies the concrete value
of that part.

`Defines` introduces a value-bearing command by an `is` or spec statement, an
optional `:=` definition, or both.

```text
[\singleton:of{a}]
Defines: S := \set@{x_ : x_ = a}
when: a is \anything
Appendix:
. called: "singleton of $a?$"
. written: "\{a?\}"
```

It accepts `abstractly:`, `using:`, `when:`, `assuming:`, `specifies:`,
`expresses:`, and the same support sections as `Declares`.

A declaration whose target destructures a tuple says what each part is in
`specifies:`:

```text
[\sign.pair]
Defines: P ::= (low, high, clamp(x_))
specifies:
. low := \zero
. high := \one
. clamp is \function:on{\reals}:to{\reals}
expresses:
. forAll: x is \real
  then:
  . piecewise:
    if: x < 0
    then: clamp(x) = low
    elseIf: x > 1
    then: clamp(x) = high
    else: clamp(x) = x
Appendix:
. called: "unit clamping triple"
```

Every item must supply a **value**, either directly with `:=` or indirectly:
`C is \real.function` states the type and a `piecewise:` in `expresses:` says
what `C` is. An item that states a specification and never defines it is an
error (``\`C\` states a specification but no value; define it with \`:=\`, define
it in \`expresses:\`, or mark this \`Defines:\` \`abstractly:\``).

A component of a specific object can be accessed without first destructuring
the object by using `..`. For example, if `\reals` defines
`Rb ::= (R, 0, 1, +, *, <=)`, then `\reals..0` denotes its `0` component.
Callable components use the same form, such as `\naturals..succ(n)`. The owner
must be a `Defines:` or `Realizes:` command; ordinary bound values continue to
use member access with one dot (`Rb.0`). Operator component names are stropped,
as in ``\reals..`*` ``. Direct component expressions are valid wherever an
ordinary expression may be a specification subject or target, for example
`n "in" \naturals..N`. The source spelling remains `..`, while the viewer
renders the resolved access with a single dot.

### Abstract declarations and `Realizes`

`abstractly:` — a zero-argument marker placed immediately after `Defines:` —
lets a declaration state a concrete thing with abstract parts. Its `is`/`"op"`
`specifies:` items are then *left open* for a realization to supply:

```text
[\naturals]
Defines: Nb ::= (N, 0, succ(n_))
abstractly:
specifies:
. N is \set
. 0 "in" N
. succ is \function:on{N}:to{N}
```

A `Realizes` supplies them:

```text
[\von.neumann.naturals]
Realizes: Nb := \naturals
specifies:
. N := ...
. 0 := ...
. succ(n_) := ...
```

The three definition kinds line up with a familiar hierarchy: a `Declares` is an
interface, a `Defines` marked `abstractly:` is an abstract base class, and a
`Defines` without it is a concrete one.

- The `Realizes:` target names the declaration it realizes with `:=`, not `is`.
  That is the general rule: a `Declares` names a **type**, so its values are
  written `X is \foo`; a `Defines` names a **value**, so it is written
  `Y := \bar`.
- The named command must be a `Defines:` marked `abstractly:`
  (``\`Realizes:\` must name a \`Defines:\` marked \`abstractly:\``).
- The `specifies:` must supply **every** symbol the declaration left abstract;
  omitting one is an error (``Missing realization for abstract symbol
  \`{symbol}\``). As in a concrete `Defines`, a `specifies:` item may state a
  type and leave the value to `expresses:`.
- A realization's components keep the types its declaration gave them, so
  destructuring a realized value types them exactly as destructuring the
  abstract declaration does.

`Realizes` accepts the same support sections as `Defines` (`using:`, `when:`,
`assuming:`, `specifies:`, `expresses:`, `Requires:`, `Enables:`, `Appendix:`,
and `Id:`).

`Refines` introduces a refined command.

```text
[\(continuous)::function:on{A}:to{B}]
Refines: f(x__)
Appendix:
. adjective: "continuous"
```

Its target may repeat the base `Declares:` target exactly or omit trailing
information it does not need. If `\function` declares `f(x__) ::= y_`, then
`Refines: f(x__) ::= y_`, `Refines: f(x__)`, and `Refines: f` are all valid.
Every part that is present must have the same structural shape as the base
target. Tuple expansions additionally match their component shapes
positionally, while component names remain local aliases.

For ordinary refined command headings, the rendered `Refines:` value makes the
inferred base type explicit even though the source need not repeat it. For
example, `[\(finite)::group]` with `Refines: G ::= (X, *, e)` is displayed as
`G ::= (X, *, e) is \group`. If the source already states an `is` relation, the
renderer does not add another one. Parameterized base types are preserved too:
under `[\(commutative)::binary.operation:on{X}]`, `Refines: x_ * y_` is
displayed as `x * y is \binary.operation:on{X}`.

A specification operator declared with a `\:...:/` heading can be refined with
the same parenthesized refinement syntax. The base operator is inferred from
the heading, just as it is for an ordinary refined command:

```text
[A \:(nonempty)::subset:/ B]
Refines: A
when: B is \set
Appendix:
. adjective: "nonempty"
. written: "A? \subset_{+} B?"
```

The refined operator can then be used in declarations and expressions:

```text
. X' \:(nonempty)::subset:/ X
```

Inside a `Refines:` `specifies:` section for the refined subject, `is` must repeat the
exact base type from after `::` in the enclosing refined heading (with `?`
optionality markers omitted). Semantically, this still adapts dynamically to
the subject's actual type (including subtypes). Thus, under
`[\(bijective)::function:?on{A}:?to{B}]`, writing
`specifies: f is \(injective, surjective)::function:on{A}:to{B}` means `f` is
injective and surjective of its type—so if `f is \(bijective)::real.function`
(where `\real.function` is a subtype of `\function:on{A}:to{B}`), it implies
`f is \(injective, surjective)::real.function`. For destructured tuple
components (such as `X` in `Refines: G ::= (X, *, e)`), `specifies:` may
likewise refine the component's inherited base type (for example,
`X is \(finite)::set`), which also propagates to subtypes of the refined type.

An explicit refined spec-infix definition is not required when the refinement
is inherited through the type the base operator extends. If `\:subset:/`
extends its left operand to `\set` and `\(nonempty)::set` is defined, then
`X' \:(nonempty)::subset:/ X` resolves implicitly. It establishes both the base
`X' \:subset:/ X` fact and `X' is \(nonempty)::set`.

Ordinary refined types keep their adjectives before the rendered type. A single
refinement such as `\(a)::type` renders as `<a> <type>`, while
`\(a, b, c)::type` renders as `(<a>, <b>, and <c>) <type>`. Refined spec-infix
forms use a different order: the rendered base relation comes first, followed by
the refinements in parentheses. Thus `X \:(a, b, c)::relation:/ Y` renders as
`<X relation Y> (<a>, <b>, and <c>)`. An explicit `written:` template remains an
override for custom notation.

#### `Refines` Refinement Markers (`implicitly:`/`explicitly:`)

A refinement of a base type is automatically available on that type's subtypes:
if `\(finite)::magma` refines `\magma` and `\group` extends `\magma`, then
`\(finite)::group` is already implied (a finite group is just a finite magma
whose carrier is a group). Authors may still want to write the
`\(finite)::group` refinement out explicitly — for documentation, or to give it
extra properties. Two optional, mutually exclusive, zero-argument marker sections
placed immediately after `Refines:` state the author's intent, and the checker
verifies the body is consistent with the marker:

```text
[\(finite)::group]
Refines: G(x__)
implicitly:
specifies: G is \(finite)::magma
Appendix:
. adjective: "finite"
```

- `implicitly:` — the group merely restates the inherited definition. The body
  must contain **nothing beyond** the inherited `specifies:` clause (the scaffolding
  `using:`/`when:`/`assuming:` sections are allowed). Adding `satisfies:`, `Requires:`,
  `Enables:`, or `Appendix:` `. justification:` is an error — mark it `explicitly:` instead.
  Furthermore, the `specifies:` clause must **literally name the parent type's
  refinement**: the same adjective(s) applied to a supertype of the refined base
  type (above, `\(finite)::magma`, because `\group` extends `\magma`). A
  `specifies:` clause that names anything else is an error.
- `explicitly:` — the group overrides the inherited definition with stronger
  meaning, so it must add **at least one** property beyond the inherited
  `specifies:` clause (for example a `satisfies:` section). If the body is only the
  inherited `specifies:`, that is the trivial case and must be marked `implicitly:`.

Both markers are only meaningful when the refined base type is itself a subtype
of another type (its own definition names a type it extends). Using either
marker on a base that is not a subtype of anything is an error. When the base is
not a subtype, no marker is written at all.

A `Declares` `specifies:` section types the described form's parts — including
the components of a destructuring target — and those facts are assumed when
checking the definition body and stored so a value of the type carries them (see
[Subtyping: The Type A `Declares` Extends](#subtyping-the-type-a-declares-extends)).

`States` defines a command-backed statement body. The `States:` section itself
takes no argument; prose describing the statement goes in `Appendix:`:

```text
[\commutative:in{M}]
States:
when: M ::= (X, *) is \magma
that:
. forAll: x, y "in" X
  then:
  . x * y = y * x
Appendix:
. called: "commutative in $M?$"
. description: "Order does not matter."
```

## Theorem-Like Groups

`Axiom`, `Theorem`, and `Conjecture` share the same assertion shape. `then:` is
required. `given:`, `where:`, `iff:`, `Proof:` (on `Theorem:` only), and
`Appendix:` are optional. A `Conjecture:` records an unproved statement. Its
optional `Appendix:` `. justification:` can capture supporting rationale or
evidence, but does not claim a proof.

The head section (`Axiom:`/`Theorem:`/`Conjecture:`) takes no argument. A
result's name is given in `Appendix:` `. called:`, exactly as for the definition
items, and renders as the card's title (whether or not the item has a command
heading).

```text
Theorem:
given:
. G ::= (X, *, e) is \group
. x "in" X
then:
. x * e = x
. e * x = x
Appendix:
. called: "identity law in a group"
```

Items in `given:` introduce available type/spec facts and declared symbols for
the theorem body. Theorem-like `given:` sections accept refined command type
expressions. Items in `where:` are local assumptions or declarations available
while checking `then:` and `iff:`; they are validated and implicitly asserted
as true (extending `asserting:` in `have:` groups), so any predicate statement
such as `A \:subset?:/ U`, `x "in"? X`, or `A is? \set` establishes its
underlying type fact (`A \:subset:/ U`, `x "in" X`, `A is \set`) for checking
`then:` and `iff:` without needing to repeat it in an `asserting:` group.

Similarly, definitions (`Declares`, `Defines`, `Realizes`, `Refines`, `States`,
`Equivalent`) and `Relation` accept an optional `assuming:` section immediately
after `when:` containing one or more clauses. Clauses in `assuming:` are
validated and implicitly asserted in the definition's checking context (just
like `where:` on propositions/`forAll:`, `suchThat:` on `exists:`/`existsUnique:`,
and `asserting:`), without adding caller-side `when:` requirements. For example,
if a callee requires `A \:subset:/ U`, a definition with `using: U is \set`,
`when: A is \set`, and `assuming: A \:subset?:/ U` can invoke it directly
without a `have: ... asserting:` escape hatch.

A theorem's optional `Proof:` appears after `then:`/`iff?:` and **before**
`Appendix:`. Although `Appendix:` follows it in source order, the proof is
checked and rendered against the complete item: it may use aliases and
item-level writing overrides declared below it, and it may cite resources listed
in `Appendix:` `. references:`. The viewer renders the proof as prose after the
theorem card and offers a source toggle for the `Proof:` section.

### Examples

`Example:` records worked mathematical content without claiming a proposition.
Its body may be empty and may freely interleave checked clauses (such as `let:`,
`forAll:`, `exists:`, or expressions) and quoted Markdown prose. Each clause
item is checked against the example's context (using `let:` or quantifiers to
bind local variables). An optional command heading names the example.

```text
[\identity.example]
Example:
. "For any set $X$, the identity function fixes every member of $X$."
. forAll: X is \set
  then:
  . let: f := \identity:on{X}
    then:
    . forAll: x "in" X
      then: f(x) = x
```

Examples accept an optional `Appendix:` containing `justification:`, `aliases:`,
`writing:`, `references:`, and `metadata:` (no documentation items such as
`called:` or `written:`).

If a theorem-like group has a command heading, that heading introduces a
signature and participates in duplicate-signature and reference checks.

## Clause Groups

Clause sections accept inline formulations or nested clause groups. Inline
clause formulations are tried as declaration statements first, then ordinary
expressions.

- **`not`** — checks the nested clause in the current context.
- **`allOf`** — checks all children; when assumed, gathers facts from children.
- **`anyOf`** — checks all children.
- **`oneOf`** — checks all children.
- **`exists`** — creates a child context from its declaration and asserts
  optional `suchThat:` clauses (including `?` predicates as underlying facts).
- **`existsUnique`** — same as `exists`, with unique-existence intent.
- **`forAll`** — creates a child context, assumes and implicitly asserts
  optional `where:` clauses (including `?` predicates as underlying facts), and
  checks `then:`.
- **`let`** — introduces one or more local bindings in a child context, assumes
  an optional `where:` guard, and checks `then:` with those bindings and
  assumptions available.
- **`if`** — assumes `if:`, checks `then:`.
- **`have`** — either a biconditional (`have:` / `iff:`, which assumes `iff:`
  and checks `have:`) or an asserted step (`have:` with optional `asserting:`,
  `by:`, and `because:`, which checks `have:` using the surrounding facts plus
  any `asserting:` items).
- **`equivalently`** — a chain of biconditionals — sugar for pairwise `iff`.
- **`piecewise`** — assumes `if:`, checks `then:`, then accepts zero or more
  `elseIf:`/`then:` pairs; the optional `else:` is checked in the outer context.

For example, a `let:` clause can introduce a local binding for use in its body:

```text
. let: y := f(x)
  where: y "in" B
  then: g(y) = x
```

The formulation language also provides builtin *command* forms used inline in
a statement position: `\\not`, `\\and`/`\\allOf`, `\\or`/`\\anyOf`,
`\\oneOf`, `\\exists`, `\\existsUnique`, `\\forAll`, `\\if`,
`\\have`, `\\let`, and `\\piecewise`. Arguments use braces and are separated
by semicolons; the accepted tails are:

- `\\exists` and `\\existsUnique`: optional `:suchThat{...}`
- `\\forAll`: optional `:where{...}`, optional `:suchThat{...}`, and required
  `:then{...}`
- `\\let`: optional `:where{...}` and required `:then{...}`
- `\\if`: optional `:then{...}`
- `\\have`: required `:iff{...}`
- `\\piecewise`: optional `:if{...}`, required `:then{...}`, and optional
  `:else{...}`
- `\\not`, `\\and`, `\\allOf`, `\\or`, `\\anyOf`, and `\\oneOf`: no tails;
  `\\not` requires exactly one clause

They are checked with the same scoping rules as their structural counterparts
where one exists. A malformed form (wrong arity, missing required tail,
unexpected tail, or unknown builtin clause command) is reported.

Declarations can combine `::=` with `:=` to introduce symbols and create local
syntactic substitutions.

```text
where:
. A ::= B := B
then:
. \foo{B}
```

If the context knows `A is \real`, then `\foo{B}` may satisfy a requirement for
`\real` because `A ::= B := B` makes the two keys normalize together.

Quantifier and `let:` declarations are local to the clause group that introduces
them. Each `elseIf:` branch has the same conditional branch behavior as the
initial `if:` branch.

## Support Sections

`Requires:` accepts:

- `capability:` groups, which define notation that is part of the construct's
  definition
- `definition:` groups of the form `\command is <spec>`, which require the
  referenced command to be a top-level `Defines:` entry whose definition
  establishes the requested fact

`Enables:` accepts:

- `capability:` groups, which define additional notation made available by the
  construct
- `from:` plus `capability:`, which defines notation made available by a cast
  source
- `from:` plus `as:`, which defines how facts from a cast source are viewed as
  facts about the described form
- `view:` groups, which state another type through which the described or
  defined object may be used

A `capability:` left-hand side may be a spec (`x_ "in" X :-> …`), an operator
form (`x_ * y_ :=> …`), a command, or a **member access** — `x.inv` — or
**member call** — `x.f(a_) :=> …`. For a member form the owner (`x`) must be
exactly the described subject; a use like `p.inv` or `p.f(v)` on a value of the
construct's type then reduces to the capability's target.

For type checking, capabilities from `Requires:` and `Enables:` are combined.
The separate sections are for communication: `Requires:` describes what the
construct has by definition, while `Enables:` describes further operations that
the construct supports.

### `Appendix:`

Auxiliary documentation, justifications, local aliases, item-level writing
overrides, references, and metadata all live inside a single `Appendix:` section
immediately before `Id:`. Documentation entries sit directly under `Appendix:`:

- `written:`
- `called:`
- `adjective:` (required by `Refines`; `Refines:` rejects `called:`)
- `description:`
- `writing:` (with `as:`, for mapping-rendering templates)
- `overview:`
- `related:`
- `discoverer:`

Alongside those documentation entries, `Appendix:` accepts up to one each of the
lowercase container entries `justification:`, `aliases:`, `writing:` (without
`as:`, for item-level `:~>` overrides), `references:`, and `metadata:` (restricted
to the subset valid for that group kind — for instance `Topic:` accepts only
`called:`, `Equivalent:` accepts documentation, `justification:`, and
`references:`, and `Example:` omits documentation items).

`. justification:` accepts `for:`/`have:` or `[label]`-headed `have:` groups,
each targeting a labeled formulation (either via a `for:` section specifying one
or more label references `(:label:)` or a `[label]` group heading) and an
optional `asserting:`, `by:`, or `because:` section. The `because:` section
accepts text `"..."` or clauses. Any group (`[label]`), single-line `. `
argument (`. [label]: ...`), or grouped expression, statement, or specification
(`(...)[:label:]` or `(. ... .)[:label:]`) elsewhere in the item may define a
label. For example, both a `specifies:` item `(.H is \set.)[:1:]` and a
`satisfies:` clause
``(.*' := \restriction:of{`*`}:on{X' \.set.cross./ X'}.)[:2:]`` can be referenced
by `. for: (:1:)` and `. for: (:2:)` in `Appendix:` `. justification:`. A
matching entry establishes the labeled formulation using any `asserting:` items
(exactly as an inline `have:` group would); when `asserting:` is absent, only
the surrounding facts are used. Its `have:` must restate that formulation, an
unmatched label is checked inline as usual, and every `. justification:` entry
must reference a defined label.

`. aliases:` accepts `alias:` groups. `. metadata:` accepts `version:`.
`. references:` contains item-wide resource references such as `$book.chapter` (the
quoted form `"$book.chapter"` is accepted too), as well as label-specific
`for:`/`entry:` groups:

```text
Appendix:
. references:
  . $book.overview
  . for: (:ref1:)
    entry: $book.chapter:page{42}
```

where `for:` takes one or more label references (`(:ref1:)`) and `entry:` takes
one or more resource references (`$book.chapter`). Labels can be defined on
groups (`[ref1]`), lines (`. [ref1]: ...`), grouped formulations
(`(...)[:ref1:]` or `(. ... .)[:ref1:]`), or quoted prose (`''quoted text''[:ref1:]`),
and referenced in `. references:` (`for: (:ref1:)`), `. justification:` (`for: (:ref1:)`),
or prose (`(:ref1:)`). Duplicate label references in `. references:` and references
to unknown labels are rejected. A resolved reference renders as the
resource title followed by its authors in parentheses. If the resource has a
URL, the citation links to it. PDF resources also accept `:page{n}`; the link's
physical PDF page is `n + offset - 1`, where `offset` defaults to `1`.
In the viewer, `Appendix:` is a supporting section and is collapsed by default
alongside `Id:`.

### Mapping writing templates

A documented `writing:`/`as:` group controls how a mapping introduced by
`Declares:` is rendered. It is valid only when the `Declares:` target is a
mapping. The `writing:` value must be either the exact mapping form or that same
form with each placeholder replaced by its ordinary name:

```text
[\real.sequence]
Declares: X ::= x(i_)
Appendix:
. writing: x(i)
  as: "x?_{i?}"
. writing: x(i_)
  as: "\left\{x?\right\}_{i_?=1}^{\infty}"
```

The ordinary form (`x(i)`) renders invocations such as `x(j)`, substituting
`x?` and `i?` with the invoked mapping and argument. The placeholder form
(`x(i_)`) renders the mapping itself, such as in
`x(i_) is \real.sequence`; its template may use the placeholder key `i_?`.
The `as:` value is raw LaTeX rendering text.

When the target has a declaration alias, as in `X ::= x(i_)`, the two
`writing:` forms still use the mapping name `x`, not the alias `X`. The same
rule applies when an output placeholder is present:
`X ::= x(i_) ::= y_` still uses `x(i)` and `x(i_)`.

`Person` groups use author headings such as `[@ada.lovelace]` and require
name text on `Person:` with optional `biography:`. `Resource` groups use resource headings such as
`[$principia]` and contain resource item groups like `title:`, `author:`,
`url:`, and `year:`. For PDFs, `offset:` is the physical page on which the
document's numbered page 1 appears.

Open-text fields are retained as prose. Command-looking text inside prose,
metadata, references, and rendering templates is not parsed as formulation
syntax for semantic reference checking.

## Aliases

Expression aliases use `:=>`.

```text
alias: f(x_) :=> x + x
```

The alias left-hand side may be a form/declaration, a simple command header, an
infix command header, or a member access/call form (`x.inv`, `x.f(a_)`). Refined
command headers are not accepted on the left-hand side. Command references inside
the right-hand expression are validated by the semantic reference walker.

Spec-operator aliases use `:->` for implication and `:<->:` for equivalence.

```text
capability: x_ "in" R :-> x is \real
capability: x_ "in" S :<->: x is \integer
capability: x_ "in" X :-> \\abstract
```

When a described command enables a spec-operator alias, the type checker can
reduce matching spec facts. If the context knows `R is \reals` and `r "in" R`,
the first alias above lets the checker establish `r is \real`; knowing only
`r is \real` does not establish `r "in" R`. The `:<->:` form permits inference
in both directions. Either arrow may have several conclusions separated by
`;`; reversing an equivalence requires every conclusion.

The conclusion may assert a refined type, for example
`x_ "in" omega :-> x_ is \(inductive)::set`. The refined fact also supplies its
base fact, so if `\(inductive)::set` refines `\set`, the checker can subsequently
establish `x is \set`.

A capability on `Declares:` is owned by the declared type and applies to every
value of that type. A capability on `Defines:` or `Realizes:` is instead owned
by the defined command value itself. For example, a capability whose target is
the local `omega` subject applies to `\omega` (and a parameterized defined
command has its actual arguments substituted into the capability), but it does
not apply to arbitrary other sets.

When a function-form definition states a function type, its input specifications
are assumptions while its definition body is checked. Consequently,
`S(n_) is \function:on{\omega}:to{\omega}` establishes `n "in" \omega` in the
body of `S`; the capability above can then establish both the refined type and
its `\set` base type for `n`.

The target of a spec-operator alias may also be a built-in keyword written with
two leading backslashes, such as `\\abstract`. Command references in every
semicolon-separated target are reference-validated. Built-in targets are
accepted by the parser but do not add ordinary reduction facts.

Collection-wide `Writing:` aliases use `:~>` and apply to plain names. They are
separate from documented mapping writing templates.

```text
Writing:
. "alpha :~> \alpha"
```

Each alias is a double-quoted string. Quotes are required because the body after
`:~>` is raw non-empty LaTeX, not parsed formulation syntax, and could otherwise
be misread as a formulation.

Top-level items supporting full or example appendices (`Declares:`, `Defines:`,
`Realizes:`, `Refines:`, `States:`, `Axiom:`, `Theorem:`, `Conjecture:`,
`Example:`, `Relation:`, and `Disambiguates:`) may carry an optional
`. writing:` entry inside `Appendix:`. It uses the same double-quoted
`"name :~> body"` form and overrides, for that item only, how the named
identifiers render — layered on top of the collection-wide `Writing:` group.

```text
[\natural]
Declares: n
Appendix:
. called: "natural"
. writing:
  . "pi :~> \varpi"
```

## Checks Performed by `mlg check`

`mlg check` runs a fixed pipeline over the collection, reporting parsing and
semantic problems as `Level::Error` diagnostics and (when error-free) validating
rendered LaTeX formulas as `Level::Warning` diagnostics.
It finishes with either `Checked N file(s)` or `Found N issue(s).`. Before
checking, unless `mlg.json` sets `"formatOnCheck": false` or `--read-only` is
passed, the collection is formatted first (`Formatted N file(s)`), and any
top-level item missing an `Id:` has one generated and written back. Passing
`--read-only` skips both formatting and on-disk `Id:` insertion and permits
missing `Id:` sections during checking.

The stages below run in order; each is enumerated so this section is the
authoritative catalog of what the tool validates. Error text is shown as a
template with `{placeholders}`.

### 1. Configuration (`mlg.json`)

Every field is required and typed. Checks: file is readable
(`Failed to read mlg.json: {error}`), valid JSON (`Invalid JSON in mlg.json`),
a JSON object (`mlg.json must be a JSON object`); each required field present
(`mlg.json is missing required field "{field}"` for `name`, `version`,
`margin`, `formatOnCheck`, `outputDir`); `name`/`version` are strings, `margin`
is a positive integer, `formatOnCheck` is a boolean, and `outputDir` is a
non-empty relative path inside the collection. The removed key `print_margin`
reports `... was renamed to "margin"`.

### 2. Collection, directory, and `toc` structure

An explicit target must be a `.mlg` file (`Not a .mlg file`), a real filesystem
entry (`Unsupported filesystem entry`), and part of the collection
(`Path is not part of the source collection`). Every directory's `toc` file is
validated against its actual children: no `Duplicate toc entry \`{name}\``,
every listed name resolves (`toc entry \`{name}\` does not match an existing
.mlg file or directory`), and every real child is listed (`Directory toc is
missing entry \`{name}\``). `toc` lines must be well formed
(`Missing toc file name`, `toc entries must be direct .mlg file or directory
names`, `toc entry title cannot be empty`).

### 3. Parsing

Parsing has three layers, each with its own diagnostics:

- **Proto (line/indentation)** — line shape, section indentation, `:` on
  section lines, argument bullets, and `. [label]: ` prefixes on single-line
  arguments (rejected on inline section arguments with `Inline arguments cannot
  have labels; write \`. [label]: ...\` on a new line instead`). Single-quoted
  formulations are rejected (`Single-quoted formulations are not allowed`).
- **Structural (groups/sections)** — each group must match its section
  pattern: a required (non-`?`) section that is missing reports
  `Expected section \`{name}\``, an out-of-order section reports `Expected
  \`{a}\` but found \`{b}\``, and an extra section reports `Unexpected section
  \`{label}\``. Unknown top-level heads report `Unexpected top-level group
  \`{other}\``. Clauses, formulations, headings, and text bodies each have
  "expected …" and "invalid …" diagnostics; `Refines` documentation rejects
  `called:` (`use adjective:`), `Topic` documentation accepts only `called:`,
  and `view:` groups require an `as:` declaration of the documented shape. `Disambiguates`
  headings and branches have their own structural rules.
- **Formulation (expressions/forms)** — token errors (`invalid token`,
  `unexpected {token}; expected {expected}`) and construct-specific errors such
  as `command headers must start with \`\\``, `expected top-level \` is \``,
  `expected top-level \`:=\``, `... \` via \``,
  `... \`:=>\``, `... \`:->\``, `Invalid clause expression in \`{label}\`:
  {error}`, and set/placeholder/operator shape errors.

### 4. `mlg` code fences in prose

A ```` ```mlg ```` fenced block inside a `Text:` value (or documentation prose)
is parsed as real source; a failure reports `Syntax error in \`mlg\` code block:
{message}`. ```` ```mlg-fragment ```` and non-`mlg` fences are skipped.

### 5. Identifiers, uniqueness, and single-instance items

Every top-level item must have `Id:` (`Top-level item must include an \`Id:\`
section`) holding a quoted UUID (`\`Id:\` section must contain a quoted UUID`,
`\`Id:\` value \`{value}\` must be a UUID`); Ids must be unique
(`Duplicate Id \`{value}\`; first used at {loc}`). At most one top-level
`Writing:` item is allowed. Command signatures must be unique across definition
kinds (`Duplicate command signature \`{sig}\` ...`); mapping-parameter headers
use their specialized signature for this check, so distinct specialized
signatures may share one general signature. Each operator/function key may have at most one `Disambiguates` (`Duplicate
disambiguation for \`{key}\``). Unrefined spec-infix headings (`\:...:/`) are
allowed only on `Declares`, and refined headings (`::`, including refined
spec-infix headings `\:(adj)::...:/`) only on `Refines`.

`SourceCollection::load` normally inserts a fresh UUID `Id:` into a missing
top-level item before these checks run (unless `--read-only` is passed), so
`mlg check`, `mlg view`, and `mlg export` may update source files. Hand-authored
or copied IDs must still be valid and unique.

Within one semantic scope, a symbol may be introduced as a defined binding only
once. Duplicate header parameters, repeated `:=` bindings, a nested quantifier
that reuses an enclosing bound function name, a `using:` declaration that
redeclares a header or target symbol, and a `view: as:` symbol that collides with
an existing symbol report `Symbol \`{name}\` has already been defined`.
Placeholders local to different function forms may repeat; the callable or value
name introduced by the form may not.

### 6. Documentation requirements

`Declares`, `Defines`, `Realizes`, and `States` must include a `called:` **or**
`written:` item directly inside `Appendix:` (reported as `{kind} entries must
include either a \`called:\` or a \`written:\` item in \`Documented:\``).
`Refines` must include an `adjective:` item instead (`Refines entries must
include an \`adjective:\` item ...`).

### 7. Command references and argument shapes

Every command-like reference must resolve to a defined signature
(`Undefined command signature \`{signature}\``) with a matching argument shape
(`Command signature \`{sig}\` expects argument shape \`{expected}\` but found
\`{actual}\``); refined references may fall back to their base command and
refinement pieces. Mapping-parameter references resolve among the specialized
definitions for their general signature and report an ambiguity when no unique
most-specific candidate exists. Command `when:`/context requirements are
checked at use
sites (`Could not establish requirement \`{fact}\` for command \`{signature}\``,
plus `Command ... does not accept ...`, `Unknown ... parameter ...`,
`Missing ... value for parameter ...`). This includes the reduction target of an
`Enables:` `capability:` — the `:->`/`:<->:` forms (`x_ "in" G :-> x_ is
\group.element:of{G}`) and the `:=>` form — so a capability that reduces to an
undefined command is reported.

### 8. Target-symbol specification (`Declares`/`Defines`/`Realizes`)

Every parameter and target symbol a definition introduces must be given a type,
exactly once.

**Header parameters.** Each needs a `when:` fact (`Missing \`when:\` requirement
for parameter \`{parameter}\``) — except the symbol the definition describes. A
spec-infix heading such as `[A \:subset:/ B]` is sugar for a command whose left
operand is the symbol being defined, so `A` is stated by the `Declares:` target
and may not appear in `when:` at all:

```text
` `when:` requirement for `A` is not allowed because `A` is what this
  definition describes; state its type on the definition's target instead `
```

`when:` says only what a *use* of the command requires of its remaining
operands.

**`Declares` target symbols.** Each must be typed directly or through the type
the definition extends (`Missing specification for target symbol \`{symbol}\`;
specify it directly or through the type the \`Declares:\` target extends`), and
**at most once**, except for compatible overlaps between subtype views stated in
`specifies:`. A symbol the target or `extends:` subtype clauses already type —
including the components a `via` reaches — may not be typed again in
`specifies:`, unless the later type is a refinement of that same base type.
Refinements are additive, so
an inherited `* is \binary.operation:on{X}` may be strengthened by
`* is \(associative)::binary.operation:on{X}`; replacing it with an unrelated
type such as `\function` is still a duplicate specification:

```text
` Duplicate specification for target symbol `X`; it is already specified by
  the `Declares:` target `
```

All of a group's subtype clauses count as one source, so two `extends:` clauses
may name the same subject or reach the same component through different views.
`when:` and `using:` are not specification sources for this rule.

Several `is ... via ...` items in `specifies:` may instead state that different
slices of one tuple implement different supertypes:

```text
[\ring]
Declares: R ::= (X, +, *, 0, 1)
specifies:
. R is \(abelian)::group via (X, +, 0)
. R is \monoid via (X, *, 1)
```

The left subject of each item must be the thing being declared (`R` here). Each
`via` entry must be a component symbol from the `Declares:` tuple, written
exactly as declared; expressions, renamed forms, foreign symbols, and repeated
symbols are invalid. The supertype supplies the component types positionally.
Two such views may overlap only when the inferred type is exactly the same — in
the example both views specify `X is \set`. Different inferred types produce a
conflicting-subtype-specification error.

**`Refines` target symbols.** These may also be inherited: a symbol the refined
base type already declares (through the type that base extends, its
`specifies:`, or its described components) counts as specified, so
`\(associative)::binary.operation:on{X}` need not respecify the `*` that
`\binary.operation:on{X}` already types.

**`Defines` target symbols.** Each must be *assigned* (`Missing definition for
target symbol \`{symbol}\`; assign it with \`:=\` ... or top-level \`expresses:\``)
at most once (`Duplicate definition for target symbol ...`). A `specifies:` item
assigns its subject, and a destructuring subject counts as assigned once
`specifies:` supplies each of its components.

A `Defines` value **must state its type** — through `... is <type>`, a
top-level coercion `\<type>@<value>`, or by assigning a `Defines:`/`Realizes:`
command expression (such as `X := \cmd{...}` or `X := A \.op./ B`), in which
case it inherits that command's declared output type:

```text
` `Defines:` target `X` must state its type: use `... is <type>` or a
  top-level `\...@...` coercion (e.g. `\set@{...}`) `
```

A bare literal `X := {…}` is rejected even when the type is inferable. A
declaration that states its parts in `specifies:` is exempt: `specifies:` states
the type instead.

**`Defines`/`Realizes` `specifies:` items.** Each must supply a **value**,
directly with `:=` or indirectly by stating a type and defining it in
`expresses:`. An item that does neither is an error:

```text
` `B` states a specification but no value; define it with `:=`, define it in
  `expresses:`, or mark this `Defines:` `abstractly:` `
```

Leaving the value out is what `abstractly:` is for; see
[Abstract declarations and `Realizes`](#abstract-declarations-and-realizes). An
item that neither defines nor specifies anything is rejected outright
(`\`specifies:\` item \`{subject}\` must either define its subject with \`:=\` or
state its type`).

### 9. `when:` clauses

`when:` may only constrain the definition's own parameters (`... is not allowed
because \`{subject}\` is not a parameter of this definition`) and only with
`<subject> is <type>` or `<subject> "op" <target>` forms.

### 10. Specifications vs. statements

An `is` specification or infix specification (`\:...:/`) *introduces* a symbol,
so it is only allowed in binding positions (`exists:`, `existsUnique:`,
`given:`, `forAll:`, `let:`, `where:`, `when:`, `assuming:`, `suchThat:`). In a
statement position (`then:`, `iff:`, `that:`, `if:`, `elseIf:`, `else:`, `not:`,
`allOf:`, …) it is rejected in favor of the predicate form `is?` / `\:...?:/`
(`An \`is\` specification introduces a symbol and is only allowed in \`exists:\`,
\`given:\`, \`forAll:\`, or \`let:\`; use the statement form \`is?\` here`).
Note that `assuming:` and `suchThat:` also accept predicate forms (`is?`,
`"op"?`, `\:...?:/`) and implicitly assert their underlying facts for downstream
type checking.

### 11. Symbol scope

Every referenced symbol must be introduced before use, or
`Unrecognized symbol \`{name}\`` is reported. Introduction sites are listed in
[Symbol Scope](#symbol-scope) below. In a binding position, the left-hand target
of `:=` introduces a defined symbol, but names used only on its right-hand side
must already be in scope. `::=` additionally introduces the names in its
expansion.

### 12. Spec facts and operators

A spec fact `x "op" T` is valid only when `T`'s type provides that operator
(`Could not validate spec fact \`{fact}\`: no provided spec operator \`"{op}"\`
is available for \`{target}\``); infix spec signatures must be defined by
`Declares`. Plain symbolic operators try an in-scope callable value, then a
`Disambiguates` entry. Only when no such entry exists do they fall back to a
capability whose owner type both operands satisfy, after reducing specification
and membership facts. Colon-qualified operators go directly to capability
lookup for their selected owner or owners. See [Operators as
Application](#operators-as-application) for the distinct paths. If none apply, `Could not resolve {label}: no matching \`Disambiguates\` entry was found`
(or `Could not resolve operator \`{symbol}\` from {source}`). Member access
reports `Could not resolve member \`{name}\` for \`{owner}\``.

### 13. Capabilities, requirements, and coercions

`Requires:`/`Enables:` capability aliases are validated: a provided spec
operator's target must be the described item; a `Required definition` must
reference a `Defines:` entry and establish its stated fact. Coercion expressions
`\<type>@<value>` are checked (`Could not coerce \`{expression}\``). Type
predicates, function-type specs, and `is` type arguments are checked
(`Could not establish predicate ...`, `Could not establish requirement ... for
function ...`, `\`{name}\` is not a known type`).

### 14. Group-specific validations

- **`Equivalent:`** — every `to:` item must be a command that uses the header's
  parameters directly (not expressions); all items must be the same definition
  kind; and their target shape, defined type, `when:` requirements, extended
  type, and capabilities must agree across members.
- **Marker sections** — `States:`, `Equivalent:`, `Disambiguates:`, the
  theorem-like heads, `abstractly:`, and `implicitly:`/`explicitly:` take no
  argument (`Section \`{label}\` does not accept content`). Prose describing
  such an item belongs in `Appendix:`.
- **`Declares:` extended type** — a `Declares:` target that states an `is`/spec
  relation may not also have an `extends:` section; the two spellings are
  equivalent, so exactly one of them carries the clauses.
- **`Defines:` `abstractly:`** — a zero-argument marker; giving it content is
  an error (`\`abstractly:\` is a marker section and takes no arguments`). It is
  accepted only on `Defines`.
- **`Realizes:`** — the target must name the declaration it realizes with `:=`
  (`A \`Realizes:\` must name the declaration it realizes with \`:=\`, as in
  \`Realizes: Nb := \naturals\``), the value must be a command
  (`\`Realizes:\` must name a command; \`{key}\` is not one`), that command must be a `Defines:` marked
  `abstractly:` (`\`Realizes:\` must name a \`Defines:\` marked \`abstractly:\`;
  \`{key}\` is a \`{kind}:\``), and its `specifies:` must supply **every** symbol
  the declaration left abstract (`Missing realization for abstract symbol
  \`{symbol}\`; a \`Realizes:\` must supply every symbol its declaration leaves
  abstract`).
- **`Refines:` `specifies:`** — the `specifies:` subject must match the `Refines:`
  subject, a `[[...]]` in it must name that subject, and a `Refines:` must have
  the form `Refines: <form>`.
- **`Refines:` refinement markers** — the optional `implicitly:`/`explicitly:`
  marker sections must take no arguments and are mutually exclusive. Either
  marker requires the refined base type to be a subtype of another type;
  `implicitly:` additionally requires the body to contain only the inherited
  `specifies:` clause (no `satisfies:`/`Requires:`/`Enables:`/`Appendix:` `. justification:`) and
  that clause to literally name the parent type's refinement (the same
  adjective(s) applied to a direct supertype of the refined base type), while
  `explicitly:` requires at least one such property beyond the inherited
  `specifies:` clause.
- **Function literals** — a function-literal parameter must be a name with a spec
  (`(x_ is ...)`), or a bare name whose type is already known from an `is`;
  otherwise it is rejected.
- **Function types** — function-type spec parameters must be written `_`
  (`Function type parameters must be \`_\``), and a call must match the function's
  arity (`Could not match function \`{name}\` with {n} argument(s)`).
- **`satisfies`** — its right-hand side must be a specification
  (`\`satisfies\` requires a specification on the right-hand side`).
- **Spec-operator targets** — each target of a `:->` or `:<->:` spec operator
  must be a value, not a type (`the target of a spec operator must be a value,
  not the type \`{signature}\``).
- **Inferred parameters** — an `X?` argument may introduce `X` only once
  (`Inferred parameter \`{name}\` is already introduced`).

### What the checker does *not* do

It is not a proof checker: it never verifies that a theorem's conclusion is
true. It checks that every formulation parses, references defined commands with
the right shapes, uses only introduced symbols, and satisfies the stated
requirements of the commands and operators it mentions.

## Symbol Scope

The checker is intentionally conservative about undeclared variables.

Symbols are introduced by:

- command header forms in definition and named theorem-like groups
- the main `Declares:`, `Defines:`, and `Refines:` subjects
- assumptions in `using:`, `when:`, theorem `given:`, and local clause groups
- local definitions such as `x := 1` and declarations such as `A ::= B := B`
- subject forms in assumed `is` or spec facts
- names inside forms, tuples, set declarations, function declarations, and
  placeholder forms

Numeric literal names made only of ASCII digits are accepted without prior
declaration.

Assumptions are processed in order. In a declaration statement, the subject and
optional `::=` expansion introduce names before any `:=` right-hand expression
is checked. Command arguments, spec targets, and names used only on the right
side of `:=` must already be known from earlier context.

An introduction cannot shadow another defined symbol in the same inherited
scope. Use a fresh name for nested quantifiers and `let:` bindings, and treat
`using:` as a place to introduce auxiliary symbols rather than to restate the
type of a header or target symbol. Section-specific constraints such as a
header parameter's required `when:` fact do not create a second binding.

Symbols used only in a conclusion must already be known. For example:

```text
Theorem:
given:
. X, Y is \set
. f is \function:on{X}:to{Y}
then:
. f is? \function:on{X}:to{Z}
```

reports `Z` as unrecognized because `Z` was not introduced by the theorem
heading, `given:`, or `where:`.

Declaration forms introduce their nested names. In:

```text
[\group]
Declares: G ::= (X, *, e) is \set via X
specifies:
. * is \function:on{X}:to{X}
. e "in" G
```

the `Declares:` form introduces `G`, `X`, `*`, and `e`. `via X` types `X`, so
only `*` and `e` remain for `specifies:`. The structural symbols are
specified outside of `when:`, and `via X` is a recognized structural view.

## Type Facts and Requirements

A command definition declares use-site requirements through `when:`. A `using:`
declaration introduces auxiliary symbols and facts for the definition itself.
At a call site, any unbound `using:` parameters, omitted optional-tail
parameters (`:?`), and `?`-suffixed inferred parameters (`X?`) are unified
together as **implicit holes** with strict constraint unification:

- Requirements mentioning holes are matched against facts in the calling
  context (with candidate-set backtracking when multiple witnesses exist).
- If two constraints force incompatible bindings for the same hole (for
  example, two subsets of distinct ambient sets `U` and `V` passed to a command
  requiring one shared implicit `U`), checking fails with
  `Unification conflict for implicit symbol ...`.
- If a hole remains unsolved by any concrete binding, the checker still verifies
  that all type constraints placed on it are mutually compatible.
- If a call supplies a `using:` symbol explicitly with `#using{...}`,
  requirements involving it are instantiated with that supplied value directly.

The remaining requirements must be provable whenever the command is used as an
expression or predicate, and whenever a parameterized command type expression is
used in an `is` statement.

```text
[\function:on{A}:to{B}]
Declares: f(x__)
when: A, B is \set
Appendix:
. called: "function"
```

A later reference to `\function:on{G}:to{G}` in either an expression or a type
assertion requires the checker to prove `G is \set`. Type assertions for
no-argument `Declares` commands are nominal: `G is \group` records that fact
without expanding the internal `\group` requirements at the assertion site.

Literal command arguments are compatible with a required nominal type when
their declared structure matches. For a mapping literal, the checker compares
the number and types of its inputs and the type of its output with the mapping
shape described by the required type. Tuple literals are compared by component
count and positional component types. Set literals are compared with the
required type's described element pattern and element types. This structural
check applies only to literals; named values continue to require ordinary type
facts.

For a builder without a condition, `x memberOf {x_ : specs}` is equivalent to
the listed specifications after binding `x_` to `x`. For a conditioned builder,
membership implies both the specifications and the `|` condition, while the
reverse direction requires the checker to establish all of them. If the
specifications hold but a condition does not, the requirement diagnostic names
the missing condition so it can be supplied or justified explicitly.

When a mapping input or output is specified by membership in a literal-backed
collection, the collection's element specification participates in this check.
Thus a parameter known to be `\natural` satisfies an expected `"in"
\naturals.set` spec when `\naturals.set` describes exactly those elements.
The mapping body is checked after resolving type-directed operators, so an
overloaded expression such as `x + y` contributes the output type of the
selected addition operator. This also works when the operator is declared as a
callable type: an addition declared as `\binary.operation:on{\naturals.set}`
inherits its application result from the codomain of the function type it
extends.

The checker understands these fact kinds:

- type facts, such as `G is \set`
- spec facts, such as `x "in" G`

It also has built-in types for meta-level checks. In particular, `\\type`
holds for command references whose top-level entry is a `Declares:` item.
Thus `\set is? \\type` succeeds when `\set` is described, while
`\sqrt is? \\type` fails when `\sqrt` is a `Defines:` item.

The built-in type `\\anything` is satisfied by any declared value. It is useful
when a definition only needs an argument to exist but should not learn anything
about that argument. A fact such as `A is \\anything` does not imply `A is \set`,
does not enable set capabilities, and does not otherwise contribute concrete
type information.

Facts can be introduced by `given:`, `where:`, `when:`, `using:`, assumed clause
groups, and expression facts such as `x is \set` or `x "in" X`.

When command arguments are substituted into requirements, local definitions are
normalized. If `A ::= B := B` is in scope, facts about `A` can satisfy
requirements about `B`, and vice versa.

Refined command type expressions produce usable refined type facts. For
example, `f is \(continuous)::function:on{A}:to{B}` can establish both the
refined requirement and its underlying function type. A composite refinement
also implies its individual refinements. The checker follows registered
refinement extension rules when establishing later requirements.

Refined command fallback shapes are also used for reference validation. If a
composed refined command is not defined directly, the checker can validate the
base command and refinement pieces for existence and arity. Requirement proving
for command use still looks up the exact command signature being used.

## Subtyping: The Type A `Declares` Extends

A `Declares` group states the type it extends in one of two equivalent ways: on
the `Declares:` target itself, or in an `extends:` section. Both introduce the
same subtype and extension implications, and **a group may use one or the other
but not both**.

The target spelling is the short one, and is what most definitions want, because
the subject is written once:

```text
[\group]
Declares: G ::= (X, *, e) is \set via X
specifies:
. * is \function:on{X}:to{X}
. e "in" G
Appendix:
. called: "group"
```

This means that if the checker knows `G is \group`, it can prove `G is \set`.
The implication is recursive, so subtype chains are followed.

`Declares: X is \magma` and

```text
Declares: X
extends: X is \magma
```

mean exactly the same thing. The `extends:` section exists for what a target
cannot express: **extending several types at once**, typically through different
views of the same tuple.

```text
[\ring]
Declares: R ::= (X, +, *, 0, 1)
extends:
. R is \(abelian)::group via (X, +, 0)
. R is \monoid via (X, *, 1)
```

The type may name a refined command, as in
`Declares: S ::= (X, *) is \(finite)::magma via (X, *)`.

An `is` relation may be followed by `via`, which both documents the view used to
regard the subtype as the supertype **and sets the types of the `via` symbols**,
so they need not be repeated in `specifies:`:

- `M ::= (X, *) is \set via X` — a single `via` symbol becomes an instance of
  the extended type, i.e. it records `X is \set`.
- `S ::= (X, *) is \magma via (X, *)` — a `via` tuple maps positionally onto the
  extended type's own components, so `X` and `*` inherit the types `\magma`
  gives its components (`X is \set`, `* is \binary.operation:on{S}`).

Because `via` supplies those types, the `specifies:` section only needs to type
components no `via` covers (for `\group` above, `*` and `e`) — and it may not
retype the ones a `via` does cover, since a symbol is specified exactly once. A
`via` without an `is` relation to accompany it is an error.

The same mapping can be written as an `is ... via ...` item inside
`specifies:` when a declaration needs several subtype views. In that spelling,
each view must be a literal slice of the `Declares:` tuple, and overlapping
components must receive exactly matching types from every supertype.

An operator-form target states its type about the operator itself, so
`Declares: x_ * y_ is \function:on{X \.cross./ X}:to{X}` records the fact about
`*`.

### Destructuring targets

A `Declares`/`Defines` target, a command parameter, or a `given:`/`using:`
binding may destructure a tuple with `::=`:

```text
Declares: M ::= (X, *)
[\magma.element:of{M ::= (X, *)}]
given: M ::= (X, *) is \magma
```

The component names (including operator components like `*`) are introduced, and
their types are inferred: from the extended type's `is`/`via` and then
`specifies:` for a `Declares` target; from the parameter's `when:` type for a
command parameter; and from the right-hand type for a `given:`/`Defines:`
binding. Components typed this way do not each need a separate `when:` entry,
and member access reaches them (`M.X`, `M.*`). Only `::=` introduces these
symbols — `:=` requires its right-hand side to already be in scope.

A subtype clause may also state a spec relation instead of an `is` relation, in
either spelling:

```text
[\element:of{X}]
Declares: x "in" X
when: X is \set
```

That records the corresponding spec fact as an implication for values of the
owning type.

Function-like types can describe their call behavior with a function type on
the right-hand side of an `is` statement:

```text
[\function:on{A}:to{B}]
Declares: f(x__) is (_ "in" A) -> (_ "in" B)
when: A, B is \set
Appendix:
. called: "function"
```

The input side contains one or more specs and the output side contains exactly
one spec. Both sides must be parenthesized, and each spec parameter must be
written as `_`. If the checker knows `f is \function:on{A}:to{B}` and
`y "in" A`, it can validate `f(y)` and prove `f(y) "in" B`.

Structural type literals use complete spec literals at every leaf. This keeps
higher-order specification operators intact instead of treating every
component as an ordinary nominal type:

```text
(_ is \natural, _ "in" \reals)
{_ is \natural : ...}
{(_ is \natural, _ "in" \reals) : ...}
(_ is \natural) -> (_ "in" \naturals)
(_ is \natural, _ "in" \reals) -> (_ is \real)
```

These types match `(x, y)`, `{x : ...}`, `{(x, y) : ...}`, `x_ => ...`, and
`(x_, y_) => ...`, respectively. Each `_` is instantiated with the matching
term component. A raw nominal tuple such as `(\natural, \real)` is not a type
literal; write `(_ is \natural, _ is \real)` instead.

The `->` form accepts one or more input spec literals and exactly one
output spec literal, so users can state unary, binary, and n-ary function types
directly. The checker retains that input arity rather than requiring users to
write nested unary function types. Function literals use `=>`, keeping type and
value syntax distinct while mirroring the `:->` and `:=>` operator forms.

For a function definition, component declarations and a whole-function
declaration are equivalent alternatives:

```text
Declares: f(x_) ::= y_
specifies:
. x_ is \real
. y_ is \real
```

```text
Declares: f(x_) ::= y_
specifies:
. f is (_ is \real) -> (_ is \real)
```

## Specification Operators

Required and enabled specification capabilities connect notation such as
membership to type facts or other spec facts.

```text
[\reals]
Declares: R
Requires:
. capability: x_ "in" R :-> x is \real
Appendix:
. called: "reals"
```

If the context contains `R is \reals` and `r "in" R`, the checker can reduce the
spec fact through the capability and establish `r is \real`.

The alias target must satisfy the requirements of any command type it uses in
the owning context. For example, if `\element.of:group{G}` requires
`G is \set`, then a capability on `\group` may alias membership to
`\element.of:group{G}` only when `G is \set` is available, commonly because
`\group` is defined as `Declares: G ::= (X, *, e) is \set via X`.

Direct spec requirements are also supported once the target type requires or
enables the operator. If `\group` has `x_ "in" G` as a capability and a command
requires `x "in" G`, then an exact matching spec fact in the context satisfies
that requirement even without reducing it to a type fact. A raw fact such as
`x "in" G` is invalid when the checker knows `G` has a type that does not enable
`"in"`.

### Build-Backed Capabilities

`Enables:` may use a `from:` group to describe capabilities supplied by a built
literal rather than by the `\\anything` type itself.

```text
[\set]
Declares: X
Requires:
. capability: x_ "in" X :-> \\abstract
Enables:
. from: Y ::= {y__ : ...}
  capability: x_ "in" X :<->: x_ memberOf Y
Appendix:
. called: "set"
```

If a value is introduced as `A := \set@{x_ : x_ is \real}`, the checker
records the literal for `A`. When it later reduces `a "in" A`, the `from:`
capability substitutes the source subject `Y` with `A`, producing
`a memberOf A`. The existing `memberOf` reducer then reads the built literal
and can establish `a is \real`.

An ordinary non-`from:` capability on an opaque target does not read a built
literal through `memberOf`. For example, `Declares: X` with
`capability: x_ "in" X :<->: x_ memberOf X` does not make
`\set@{...}` expose the literal's element facts. Use a structural target such as
`Declares: X ::= {x__ : ...}` or an explicit `from:` capability for that.

A `from:` group may also use `as:` with an expression binding, for example:

```text
Enables:
. from: P ::= {(p_, q_) : ...}
  as: f(p_) := q_
```

This records and validates the view from the source structure to the
described form. If `F := \function@{(p_, q_) : q_ is \set}`, the binding
lets the checker use facts about `q_` from the source literal as facts about
`F(p_)`; for example it can establish `F(a) is \set` when the source literal
supports that substitution.

### Coercion Expressions (`\type@value`)

An expression may coerce a value to a stated type using a command type followed
by `@` and the value. It succeeds when the value already has that type, reaches
it through type extension, or has an applicable `Enables:` `view:`.

```text
X := \set@{x_ : x_ is \real}
n := \rational@k
```

This is also a way to state a `Defines:` value's type without `is` — a top-level coercion such as
`X := \set@{...}` is sugar for `... is \set` (see the target-symbol check
above). A coercion whose value cannot be viewed at the requested type reports
`Could not coerce \`{expression}\``.

### View Groups

An `Enables:` `view:` group declares a type through which the described or
defined object can be used:

```text
[\integer]
Declares: n
Enables:
. view:
  as: r := \as.rational{n} is \rational
  signifies: n \.embedded.to./ r
```

`view:` is a zero-argument marker. Its required `as:` line has exactly the form
`<symbol> := <expression> is <type>`: it introduces one symbol for the new view,
defines that symbol by the expression, and gives it a type. The relation must be
ordinary `is`; quoted specification operators are not accepted. The optional
`signifies:` statement is checked with the introduced symbol, its definition,
and its type in scope.

A view on a `Defines:` item applies directly to that defined command. A
structured value can expose one component without assigning that component's
type to the whole target:

```text
[\naturals]
Defines: Nb ::= (N, 0, S(n_))
abstractly:
specifies:
. N is \set
. 0 "in" N
. S is \function:on{N}:to{N}
Enables:
. view:
  as: X := N is \set
```

This makes `\naturals` usable where a `\set` is required, while `Nb` remains
the structured value rather than acquiring `\set` as a definition output type.

When the right-hand side of `:=` is a name or a tuple made only of names, type
information follows through those names. Thus a fact about `\naturals` as a set
is checked against `\naturals..N`; if `N` is defined by a set-builder, membership
can continue reducing through that definition. When the right-hand side is any
other expression, the checker knows only the introduced view symbol's advertised
type; it does not equate downstream facts with the expression.

Views are used for resolved command requirements and coercions, but not to choose
an overloaded operator or a `Disambiguates:` branch.

## Operators as Application

For implementation-oriented pseudocode covering type facts and every binary
operator spelling, see
[Type and Operator Resolution](type_and_operator_resolution.md).

A named operator and a symbolic operator both desugar to application when they
name something callable:

- **`x |op| y` means `op(x, y)`**, `f| x` and `x |f` mean `f(x)`. The `|op|`
  content may be a dotted **member path** such as `|M.*|` or `|x.y.z|`, which
  tracks down through a value's fields: `x |M.*| y` is `M.*(x, y)`, reaching the
  `*` component of a destructured `M ::= (X, *)`.
- **A symbolic operator `x * y` desugars to `*(x, y)` when `*` names a bound
  value** in scope (for example the operation component of a destructured
  magma). Otherwise `*`, `+`, … keep their built-in arithmetic resolution.

For a plain symbolic operator, the checker first uses a bound callable symbol.
Otherwise a `Disambiguates:` entry owns resolution: its first matching branch
wins, or its `else:` is used. An entry with no matching branch and no `else:`
is an error, even if an operand type provides a capability.

Only when no `Disambiguates:` entry exists does a plain operator fall back to
a provided capability whose owner type both operands satisfy. This path first
materializes specification and membership reductions. For example, if
`y "in" M` implies `y is \magma.element` and that type enables multiplication,
`y * y` can use the element-owned capability.

Colon-qualified spellings instead go directly to provided capability lookup:

| Spelling | Required ownership |
| --- | --- |
| `x :* y` | The left operand satisfies the capability's owner type. |
| `x *: y` | The right operand satisfies the capability's owner type. |
| `x :*: y` | Both operands satisfy the same capability's owner type. |

Extensions can establish ownership. Lookup selects the first matching registered
capability; it does not compute a least common ancestor or rank specificity.
These explicit paths neither fall back to `Disambiguates:` nor first
materialize specification/membership reductions. After selection, the target is
checked with actual operands substituted, including its requirements. Views do
not select these capabilities or disambiguation branches.

Plain named operators remain function-call sugar; colon-qualified named
operators use the ownership modes above. Plain `=` and `!=` first try a
common-owner capability and otherwise are accepted as builtin statements for
declared operands without requiring a type-specific equality capability.

A capability may also declare a **bracketed placeholder operator**
`x_ [*] y_`, where `[*]` names a symbol drawn from the definition's
inputs/`Declares:` (here the `*` component of `M ::= (X, *)`) rather than a
fixed character. The provided operator's name is then the operand's concrete
operation symbol.

## MathLingua In Prose

Quoted prose, including `Text:`, descriptions, and theorem `Proof:`, may contain
inline `{. expression .}` or display `{{. expression .}}` MathLingua fragments,
theorem-like references `{: \name :}`, labeled quotes `''quoted text''[:label:]`,
and label references `(:label:)` (or `(:l1, l2:)`).
They are parsed, semantically checked, and rendered as mathematics or linked
citations. For example:

```text
Text: "Let {. G ::= (X, *, e) is \group .} and {. x "in" X .}. By {: \identity.law :}, {{. x * e = x .}}."
```

The `{: ... :}` syntax is reserved exclusively for referencing axioms, conjectures,
or theorems. The enclosed content must be a bare command `\name` that resolves to
an `Axiom:`, `Conjecture:`, or `Theorem:`. Axioms, conjectures, and theorems are
not permitted inside `{. ... .}` or `{{. ... .}}`.

Labeled prose quotes `''quoted text''[:label:]` render the text between
double single-quotes (`''...''`) in italics followed by a bracketed citation link
when `Appendix:` `. references:` includes a matching `. for: (:label:) / entry: $resource` entry.
Standalone label references `(:label:)` in prose refer to any label defined in the
enclosing item.

A declaration fragment using `is`, a quoted specification operator, or `:=`
introduces names for later fragments in the same text value. The initial scope
inherits the enclosing item's available symbols. Theorem proof prose can use
heading, `given:`, `where:`, `suchThat:`, and item-local alias names, but not
names local to the conclusion.

Use balanced, properly nested `<<name>>` and `<</name>>` markers to delimit a
local prose scope. Its bindings disappear when it closes; the markers themselves
do not render. Without an explicit marker, the scope lasts for one text value.
Malformed fragments, unmatched markers, and out-of-scope names are errors.

Inline Markdown code spans (`` `...` ``) and fenced code blocks
(```` ```...``` ````) are skipped during prose-fragment and scope-marker
scanning, so literal delimiters inside code spans or fences do not trigger
fragment parsing. Outside of code spans and `$...$`/`$$...$$` math, HTML
character entities (named, decimal, and hex) are decoded during rendering.
Fenced blocks tagged `mlg` are structurally syntax-checked as standalone
documents; blocks tagged `mlg-fragment` skip that check.

## Rendering Metadata

`called:` entries provide plain-text rendering names. They may contain math
substitution markers such as `$A?$`.

```text
Appendix:
. called: "function on $A?$ to $B?$"
```

`written:` entries provide math-mode rendering templates.

```text
Appendix:
. written: "f? \: : \: A? \rightarrow B?"
```

A template placeholder may use either the source placeholder spelling or its
normalized parameter name. For a header parameter `n_`, both `n_?` and `n?`
match the same value. This is useful when mirroring a function-form heading
literally, such as `S(n_?)`, without exposing the placeholder suffix in rendered
output.

### Placeholder parentheses

A placeholder may carry a `+` or `-` before its `?` to control the parentheses
around the value substituted into it. The modifier is not part of the name, so
`A?`, `A+?`, and `A-?` all substitute the same value `A`.

- `A?` — substitutes the value exactly as rendered.
- `A+?` — wraps the value in exactly one pair of parentheses, unless it is a
  single atom.
- `A-?` — removes every pair of parentheses wrapping the value.

With `A` bound to each of the following, the three forms render as (shown
`A?` / `A+?` / `A-?`):

- `A = 1+2` → `1 + 2` / `(1 + 2)` / `1 + 2`
- `A = (1+2)` → `(1 + 2)` / `(1 + 2)` / `1 + 2`
- `A = (((1+2)))` → `(((1 + 2)))` / `(1 + 2)` / `1 + 2`
- `A = a` → `a` / `a` / `a`

`A+?` never doubles parentheses: the value is first reduced to its bare form and
then wrapped once. Only parentheses that enclose the *whole* value are removed, so
`(1+2)+(3+4)` is left intact by `A-?` — its leading `(` closes before the end and
therefore does not wrap the expression.

A value counts as a single atom, and so is left unwrapped by `A+?`, when it
contains no space or comma outside of a bracket. That covers names (`a`, `x_1`),
single commands (`\emptyset`, `\mathsf{Field}_{V}`), and function calls (`f(x)`),
but not compound expressions (`1 + 2`) or comma-separated tuples (`X, Y`).

A modifier only applies when the `+` or `-` sits between the name and the `?`, so
`A?-B?` is still a placeholder, a literal `-`, and another placeholder. Where a
template is rendered without values — a card title, for instance — a modifier has
nothing to act on and shows the same bare name that `A?` does.

### Variadic placeholders

A variadic header parameter may be used in `called:` and `written:` just like an
ordinary placeholder. With `x...` in the header, `x?`, `x+?`, and `x-?` insert
the whole variadic value and apply the usual parenthesis rule. At an invocation,
the concrete arguments are used; in a definition title without concrete values,
the symbolic rendering is used.

Three suffix forms control how the individual values are combined:

- `x?{...A}` appends `A` to every value.
- `x?{B...}` prepends `B` to every value.
- `x?{...C...}` inserts `C` between adjacent values.

The `A`, `B`, or `C` body may be arbitrary template text, including LaTeX. For
example, `x?{...\text{ and }...}` renders three arguments as
`x_1 \text{ and } x_2 \text{ and } x_3`.

A 2D variadic placeholder nests the element notation inside a row notation:

```text
x?{R...{...C}}
x?{{...C}...R}
x?{L...{...C}...R}
```

The inner braces use the same prefix (`{C...}`), postfix (`{...C}`), or infix
(`{...C...}`) rules across the elements of each row. Text before the inner
braces is applied at the start of every row and text after it at the end of
every row. For example,
`\left[ x?{{...,...}\\} \right]` joins columns with commas and appends a
LaTeX row break to every row, rendering the supplied argument as a matrix in
square brackets.

The same expansion is used for a definition card's symbolic title. A header
bounded by `(m,n)` therefore renders symbolic first, indexed, and last rows and
columns (with ellipsis rows between them) through the nested template instead
of displaying the raw `{...}` notation.

Both `called:` and `written:` templates support conditional fragments:

```text
@[U]{_{U?}}:{_X}
@[x, y]{x? + y?}
```

The first branch is rendered only when every variable listed in `[...]` has a
substitution value. The optional `:{...}` branch is rendered otherwise. If the
fallback branch is omitted, the conditional renders nothing when the variables
are not all present. Conditional fragments may be nested.

The renderer uses these entries to display commands, forms, and definitions.
The semantic checker requires `Declares`, `Defines`, `Realizes`, and `States` to
include at least one `called:` or `written:` item directly under `Appendix:`. A
`Refines:` group instead requires an `adjective:` item and rejects `called:`.

### Card titles

When an `Appendix:` section supplies both a `called:` and a `written:` form, the
item's card is titled with both: the human name, a wide space, then the written
notation, which the viewer renders muted so it reads as "and here is its symbol"
rather than as a second, competing title.

```text
[\empty.set]
Declares: X
Appendix:
. called: "empty set"
. written: "\emptyset"
```

That card is titled "Empty set  $\emptyset$" (with `$\emptyset$` muted). An item
documented with only one of the two forms is titled with that form alone.

The title always shows the name first and the notation second, whichever order
the two are listed in. When rendering `is` statements inline, `written:` takes
precedence over `called:` whenever present (falling back to `called:` otherwise).

A `written:` nested inside a `called:` group documents that called form, so it
pairs with it in the title just as a top-level `written:` would.

`Refines:` items are named by an `adjective:` rather than a `called:`, so their
titles are unaffected. If an `adjective:` item lists multiple alternative texts,
only the first is used as the card title and the rendered refinement name.

## Current Footguns

These behaviors are intentionally documented because authors will run into
them.

- Section order is strict, and capitalization is exact.
- Group kind is chosen by the first section label, not by the heading.
- Some singular sections keep only the first valid parsed value and ignore extra
  valid values.
- Ordinary quoted text decodes only `\"`; triple-quoted text is literal. Other
  backslashes are preserved in both forms.
- Section-shaped colons in non-text argument lines start nested groups.
- Clause formulation arguments are parsed in fallback order: declaration
  statement, then expression.
- Empty documents are accepted.
- Heading-only groups are not valid structural groups.
- One-element tuples are not supported.
- Subset syntax only supports the three name-only shapes listed above.
- Refined command expressions are not ordinary expressions.
- Quoted operators are stricter in lexer-driven expressions than in raw
  statement helpers.
- Command tail parts require `{...}` arguments.

When in doubt about exact syntax, use [structural_syntax.md](structural_syntax.md)
and [formulation_syntax.md](formulation_syntax.md) as the parser-level source of
truth.
