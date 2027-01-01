//! Autocomplete support for the Mathlingua language server.
//!
//! Three cursor contexts are handled:
//!
//!   * **After / within a top-level group** (e.g. on a blank line under
//!     `Defines:`): suggest the next valid section(s) for that group, in order.
//!   * **On a `. ` argument bullet**: suggest the groups that can start there
//!     (clause groups like `forAll:` / `exists:`, or the item groups valid for
//!     the enclosing section such as `written:` under `Documented:`).
//!   * **While typing a `\`-command** (e.g. `\f`): suggest the command
//!     signatures declared by top-level `[...]` headings, inserted as snippets
//!     whose placeholders are the parameter names (`\function:on{A}:to{B}`).
//!
//! The section orders below mirror the `identify_sections(...)` calls in
//! [`crate::frontend::structural::parser`], which are the language's source of
//! truth for section names, order and optionality. If a group's sections change
//! there, update the corresponding entry here.
use std::collections::HashSet;

/// What a candidate inserts, so the server can pick the matching LSP
/// completion-item kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    /// A group / section header (e.g. `when:`).
    Section,
    /// A `\`-command signature (e.g. `\function:on{A}:to{B}`).
    Command,
    /// A `$`-resource reference (e.g. `$ahlfors.1979`).
    Resource,
}

/// A single completion suggestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionCandidate {
    /// The section / group name without its trailing colon (e.g. `when`), or
    /// the full command signature for command candidates.
    pub label: String,
    /// The text to insert. For command candidates this is LSP snippet syntax
    /// (see [`CompletionCandidate::snippet`]).
    pub insert: String,
    /// Human-readable context shown next to the label.
    pub detail: String,
    /// Whether `insert` uses LSP snippet syntax (tab stops / placeholders).
    pub snippet: bool,
    /// Number of characters immediately before the cursor that the insertion
    /// should replace. `0` inserts at the cursor with no replacement.
    pub replace_chars: usize,
    /// The kind of candidate, used to choose the LSP completion-item kind.
    pub kind: CandidateKind,
}

/// A command signature harvested from a top-level `[...]` heading, e.g.
/// `\function:on{A}:to{B}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    /// The signature text exactly as written between the brackets.
    pub text: String,
    /// The group label on the line below the heading (`Declares`, `Defines`,
    /// ...), shown as completion detail.
    pub kind: Option<String>,
}

/// A resource entry harvested from a top-level `[$...]` heading, e.g.
/// `$ahlfors.1979`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceEntry {
    /// The resource identifier including its leading `$` (e.g. `$ahlfors.1979`).
    pub name: String,
    /// Human-readable summary (title / author) shown next to the label.
    pub detail: String,
}

/// Compute completions for `text` at the zero-based `line` / `character`
/// (character counted in Unicode scalar values, which matches LSP offsets for
/// the ASCII section syntax handled here), including both `\`-command
/// signatures and `$`-resource references.
pub fn complete_with_signatures_and_resources(
    text: &str,
    line: usize,
    character: usize,
    signatures: &[Signature],
    resources: &[ResourceEntry],
) -> Vec<CompletionCandidate> {
    let lines: Vec<&str> = text.split('\n').collect();
    if line >= lines.len() {
        return Vec::new();
    }
    let cur = lines[line];
    let before: String = cur.chars().take(character).collect();

    if let Some(items) = resource_param_completions(&lines, line, &before) {
        return items;
    }
    if let Some(items) = resource_completions(&lines, line, &before, resources) {
        return items;
    }
    if let Some(items) = command_completions(&before, signatures) {
        return items;
    }
    if is_bullet_prefix(&before) {
        return bullet_completions(&lines, line, &before);
    }
    let sections = section_completions(&lines, line, &before);
    if !sections.is_empty() {
        return sections;
    }
    formulation_keyword_completions(&before)
}

/// Harvest the `$`-resource entries declared by top-level `[$...]` headings in
/// `text`. Extracts the resource's `. title:` (and `. author:` when present) to
/// populate the completion detail string.
pub fn collect_resources(text: &str) -> Vec<ResourceEntry> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut resources = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.len() < 3 || !trimmed.starts_with("[$") || !trimmed.ends_with(']') {
            continue;
        }
        let inner = trimmed[1..trimmed.len() - 1].trim();
        if !inner.starts_with('$') || inner.len() < 2 {
            continue;
        }
        if heading_kind(&lines, index).as_deref() != Some("Resource") {
            continue;
        }
        let detail = extract_resource_detail(&lines, index);
        resources.push(ResourceEntry {
            name: inner.to_string(),
            detail,
        });
    }
    resources
}

/// Harvest the command signatures declared by top-level `[...]` headings in
/// `text`. A heading is a line whose trimmed form starts with `[` and ends with
/// `]`; only those whose body starts with `\` (command signatures) are kept.
pub fn collect_signatures(text: &str) -> Vec<Signature> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut signatures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.len() < 2 || !trimmed.starts_with('[') || !trimmed.ends_with(']') {
            continue;
        }
        let inner = trimmed[1..trimmed.len() - 1].trim();
        if !inner.starts_with('\\') {
            continue;
        }
        signatures.push(Signature {
            text: inner.to_string(),
            kind: heading_kind(&lines, index),
        });
    }
    signatures
}

// =============================================================================

/// One section within a group: its name and whether it is required.
type Section = (&'static str, bool);

/// A top-level group: the head section label plus the ordered section list
/// (including the head as the first, required, entry).
struct GroupSpec {
    head: &'static str,
    sections: &'static [Section],
}

// Shared tail present on every definition/theorem-like group.
// (Kept inline in each spec for clarity rather than concatenated at runtime.)

const GROUPS: &[GroupSpec] = &[
    GroupSpec {
        head: "Title",
        sections: &[("Title", true), ("Id", false)],
    },
    GroupSpec {
        head: "SectionTitle",
        sections: &[("SectionTitle", true), ("Id", false)],
    },
    GroupSpec {
        head: "SubsectionTitle",
        sections: &[("SubsectionTitle", true), ("Id", false)],
    },
    GroupSpec {
        head: "Text",
        sections: &[("Text", true), ("Id", false)],
    },
    GroupSpec {
        head: "Writing",
        sections: &[("Writing", true), ("Id", false)],
    },
    GroupSpec {
        head: "Example",
        sections: &[("Example", true), ("Appendix", false), ("Id", false)],
    },
    GroupSpec {
        head: "Declares",
        sections: &[
            ("Declares", true),
            ("using", false),
            ("when", false),
            ("extends", false),
            ("specifies", false),
            ("satisfies", false),
            ("Requires", false),
            ("Enables", false),
            ("Appendix", false),
            ("Id", false),
        ],
    },
    GroupSpec {
        head: "Defines",
        sections: &[
            ("Defines", true),
            ("abstractly", false),
            ("using", false),
            ("when", false),
            ("specifies", false),
            ("expresses", false),
            ("Requires", false),
            ("Enables", false),
            ("Appendix", false),
            ("Id", false),
        ],
    },
    GroupSpec {
        head: "Realizes",
        sections: &[
            ("Realizes", true),
            ("using", false),
            ("when", false),
            ("specifies", false),
            ("expresses", false),
            ("Requires", false),
            ("Enables", false),
            ("Appendix", false),
            ("Id", false),
        ],
    },
    GroupSpec {
        head: "Refines",
        sections: &[
            ("Refines", true),
            ("implicitly", false),
            ("explicitly", false),
            ("using", false),
            ("when", false),
            ("specifies", false),
            ("satisfies", false),
            ("Requires", false),
            ("Enables", false),
            ("Appendix", false),
            ("Id", false),
        ],
    },
    GroupSpec {
        head: "States",
        sections: &[
            ("States", true),
            ("using", false),
            ("when", false),
            ("that", true),
            ("Requires", false),
            ("Enables", false),
            ("Appendix", false),
            ("Id", false),
        ],
    },
    GroupSpec {
        head: "Axiom",
        sections: THEOREM_LIKE_AXIOM,
    },
    GroupSpec {
        head: "Theorem",
        sections: THEOREM_LIKE_THEOREM,
    },
    GroupSpec {
        head: "Conjecture",
        sections: THEOREM_LIKE_CONJECTURE,
    },
    GroupSpec {
        head: "Disambiguates",
        sections: &[
            ("Disambiguates", true),
            ("when", false),
            ("to", false),
            ("else", false),
            ("Appendix", false),
            ("Id", false),
        ],
    },
    GroupSpec {
        head: "Person",
        sections: &[("Person", true), ("biography", false), ("Id", false)],
    },
    GroupSpec {
        head: "Resource",
        sections: &[("Resource", true), ("Id", false)],
    },
    GroupSpec {
        head: "Specify",
        sections: &[("Specify", true), ("Id", false)],
    },
    GroupSpec {
        head: "Relation",
        sections: RELATION_UNDIRECTED,
    },
    GroupSpec {
        head: "Equivalent",
        sections: &[
            ("Equivalent", true),
            ("using", false),
            ("when", false),
            ("to", true),
            ("Appendix", false),
            ("Id", false),
        ],
    },
    GroupSpec {
        head: "Views",
        sections: VIEWS_DIRECTED,
    },
    GroupSpec {
        head: "Topic",
        sections: &[
            ("Topic", true),
            ("within", false),
            ("Related", false),
            ("Appendix", false),
            ("Id", false),
        ],
    },
];

const RELATION_UNDIRECTED: &[Section] = &[
    ("Relation", true),
    ("using", false),
    ("between", true),
    ("and", true),
    ("when", false),
    ("specifies", false),
    ("Appendix", false),
    ("Id", false),
];

const RELATION_DIRECTED: &[Section] = &[
    ("Relation", true),
    ("using", false),
    ("from", true),
    ("to", true),
    ("when", false),
    ("specifies", false),
    ("Appendix", false),
    ("Id", false),
];

const VIEWS_DIRECTED: &[Section] = &[
    ("Views", true),
    ("canonically", false),
    ("using", false),
    ("when", false),
    ("from", true),
    ("where", false),
    ("to", true),
    ("through", false),
    ("means", false),
    ("Appendix", false),
    ("Id", false),
];

const VIEWS_BIDIRECTIONAL: &[Section] = &[
    ("Views", true),
    ("canonically", false),
    ("using", false),
    ("when", false),
    ("between", true),
    ("where", false),
    ("and", true),
    ("where", false),
    ("through", false),
    ("means", false),
    ("Appendix", false),
    ("Id", false),
];

// `Axiom`/`Theorem`/`Conjecture` share one shape (see
// `parse_argument_theorem_like`), with an additional optional `Proof:` section
// on the theorem form.
const THEOREM_LIKE_AXIOM: &[Section] = &[
    ("Axiom", true),
    ("given", false),
    ("where", false),
    ("then", true),
    ("iff", false),
    ("Appendix", false),
    ("Id", false),
];

const THEOREM_LIKE_THEOREM: &[Section] = &[
    ("Theorem", true),
    ("given", false),
    ("where", false),
    ("then", true),
    ("iff", false),
    ("Proof", false),
    ("Appendix", false),
    ("Id", false),
];

const THEOREM_LIKE_CONJECTURE: &[Section] = &[
    ("Conjecture", true),
    ("given", false),
    ("where", false),
    ("then", true),
    ("iff", false),
    ("Appendix", false),
    ("Id", false),
];

/// Clause groups that may start inside a clause-valued section (`when:`,
/// `then:`, `satisfies:`, ...). Mirrors the clause dispatcher in the parser.
const CLAUSE_STARTERS: &[&str] = &[
    "not",
    "allOf",
    "anyOf",
    "oneOf",
    "exists",
    "existsUnique",
    "forAll",
    "let",
    "if",
    "have",
    "equivalently",
    "piecewise",
];

/// Sections whose bullets contain clauses, so a bullet there can start a clause
/// group.
const CLAUSE_SECTIONS: &[&str] = &[
    "when",
    "then",
    "where",
    "have",
    "notice",
    "thus",
    "iff",
    "satisfies",
    "suchThat",
    "that",
    "specifies",
    "expresses",
];

/// Section orders for the nested groups that appear on argument bullets:
/// clause groups (`forAll:`, `exists:`, ...) and typed item groups (`from:`,
/// `view:`, ...). Mirrors their `identify_sections(...)` calls in the
/// parser. Single-section groups are omitted (they have no "next section").
const NESTED_GROUPS: &[(&str, &[Section])] = &[
    // clause groups
    ("exists", &[("exists", true), ("suchThat", false)]),
    (
        "existsUnique",
        &[("existsUnique", true), ("suchThat", false)],
    ),
    (
        "forAll",
        &[("forAll", true), ("where", false), ("then", true)],
    ),
    (
        "forArbitrary",
        &[("forArbitrary", true), ("where", false), ("then", true)],
    ),
    ("let", &[("let", true), ("where", false), ("then", true)]),
    ("if", &[("if", true), ("then", true)]),
    ("have", &[("have", true), ("iff", true)]),
    (
        "notice",
        &[
            ("notice", true),
            ("by", false),
            ("because", false),
            ("thus", true),
        ],
    ),
    (
        "piecewise",
        &[
            ("piecewise", true),
            ("if", true),
            ("then", true),
            ("elseIf", false),
            ("then", false),
            ("else", false),
        ],
    ),
    // item groups
    ("alias", &[("alias", true), ("written", false)]),
    ("capability", &[("capability", true), ("written", false)]),
    (
        "from",
        &[
            ("from", true),
            ("capability", false),
            ("as", false),
            ("written", false),
        ],
    ),
    ("called", &[("called", true), ("written", false)]),
    ("writing", &[("writing", true), ("as", true)]),
    ("decimal", &[("decimal", true), ("is", true)]),
    (
        "zeroOrPositiveInt",
        &[("zeroOrPositiveInt", true), ("is", true)],
    ),
    ("positiveInt", &[("positiveInt", true), ("is", true)]),
    ("int", &[("int", true), ("is", true)]),
    ("to", &[("to", true), ("specifies", true)]),
    ("for", &[("for", true), ("entry", true)]),
    // Stage 5 property groups
    ("reflexive", &[("reflexive", true), ("by", true)]),
    ("irreflexive", &[("irreflexive", true), ("by", true)]),
    ("symmetric", &[("symmetric", true), ("by", true)]),
    ("asymmetric", &[("asymmetric", true), ("by", true)]),
    ("antisymmetric", &[("antisymmetric", true), ("by", true)]),
    ("transitive", &[("transitive", true), ("by", true)]),
    ("total", &[("total", true), ("by", true)]),
    ("converseOf", &[("converseOf", true), ("by", true)]),
    ("strictOf", &[("strictOf", true), ("by", true)]),
    ("commutative", &[("commutative", true), ("by", true)]),
    ("associative", &[("associative", true), ("by", true)]),
    ("idempotent", &[("idempotent", true), ("by", true)]),
    ("identity", &[("identity", true), ("by", true)]),
];

/// For sections whose bullets contain typed item groups, the group labels that
/// can start there. Mirrors the per-section item dispatchers in the parser.
fn item_starters(section: &str) -> Option<&'static [&'static str]> {
    Some(match section {
        "Appendix" => &[
            "written",
            "forwardWritten",
            "reverseWritten",
            "called",
            "adjective",
            "writing",
            "overview",
            "description",
            "related",
            "discoverer",
            "justification",
            "aliases",
            "references",
            "metadata",
            "properties",
        ],
        "Enables" => &["capability", "from"],
        "Requires" => &["capability", "definition"],
        "justification" => &["have"],
        "because" => &["have", "notice", "unverified"],
        "properties" => &[
            "automatic",
            "for",
            "reflexive",
            "irreflexive",
            "symmetric",
            "asymmetric",
            "antisymmetric",
            "transitive",
            "total",
            "converseOf",
            "strictOf",
            "commutative",
            "associative",
            "idempotent",
            "identity",
        ],
        "has" => &[
            "reflexive",
            "irreflexive",
            "symmetric",
            "asymmetric",
            "antisymmetric",
            "transitive",
            "total",
            "converseOf",
            "strictOf",
            "commutative",
            "associative",
            "idempotent",
            "identity",
        ],
        "references" => &["for"],
        "metadata" => &["version"],
        "aliases" => &["alias"],
        "Specify" => &["decimal", "zeroOrPositiveInt", "positiveInt", "int"],
        "Resource" => &[
            "title",
            "author",
            "offset",
            "url",
            "homepage",
            "type",
            "edition",
            "editor",
            "institution",
            "journal",
            "publisher",
            "volume",
            "month",
            "year",
            "description",
        ],
        "Related" => &["to"],
        "Example" => CLAUSE_STARTERS,
        _ => return None,
    })
}

/// Built-in `\\...` types, specifiers, and clause/variadic commands.
/// Tuple is `(label, snippet_or_plain, is_snippet, detail)`.
const BUILTIN_COMMANDS: &[(&str, &str, bool, &str)] = &[
    // Built-in types & specifiers
    ("\\\\expression", "\\\\expression", false, "builtin type"),
    ("\\\\statement", "\\\\statement", false, "builtin type"),
    (
        "\\\\specification",
        "\\\\specification",
        false,
        "builtin type",
    ),
    ("\\\\type", "\\\\type", false, "builtin type"),
    ("\\\\anything", "\\\\anything", false, "builtin type"),
    ("\\\\symbol", "\\\\symbol", false, "builtin type"),
    ("\\\\symbolicForm", "\\\\symbolicForm", false, "builtin type"),
    ("\\\\abstract", "\\\\abstract", false, "builtin specifier"),
    ("\\\\encoding", "\\\\encoding", false, "builtin specifier"),
    ("\\\\dynamic", "\\\\dynamic", false, "builtin specifier"),
    // Built-in clause & variadic commands
    (
        "\\\\not{P}",
        "\\\\\\\\not{${1:P}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\and{P, Q}",
        "\\\\\\\\and{${1:P}, ${2:Q}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\allOf{P, Q}",
        "\\\\\\\\allOf{${1:P}, ${2:Q}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\or{P, Q}",
        "\\\\\\\\or{${1:P}, ${2:Q}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\anyOf{P, Q}",
        "\\\\\\\\anyOf{${1:P}, ${2:Q}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\oneOf{P, Q}",
        "\\\\\\\\oneOf{${1:P}, ${2:Q}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\exists{x}:suchThat{P}",
        "\\\\\\\\exists{${1:x}}:suchThat{${2:P}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\existsUnique{x}:suchThat{P}",
        "\\\\\\\\existsUnique{${1:x}}:suchThat{${2:P}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\forAll{x}:where{P}:then{Q}",
        "\\\\\\\\forAll{${1:x}}:where{${2:P}}:then{${3:Q}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\if{P}:then{Q}",
        "\\\\\\\\if{${1:P}}:then{${2:Q}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\have{P}:iff{Q}",
        "\\\\\\\\have{${1:P}}:iff{${2:Q}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\let{x}:where{P}:then{Q}",
        "\\\\\\\\let{${1:x}}:where{${2:P}}:then{${3:Q}}",
        true,
        "builtin clause",
    ),
    (
        "\\\\piecewise:if{P}:then{A}:else{B}",
        "\\\\\\\\piecewise:if{${1:P}}:then{${2:A}}:else{${3:B}}",
        true,
        "builtin expression",
    ),
    (
        "\\\\symbol:for{x}",
        "\\\\\\\\symbol:for{${1:x}}",
        true,
        "builtin expression",
    ),
    (
        "\\\\value:for{xs}",
        "\\\\\\\\value:for{${1:xs}}",
        true,
        "builtin expression",
    ),
    (
        "\\\\symbolicForm:of{e}",
        "\\\\\\\\symbolicForm:of{${1:e}}",
        true,
        "builtin expression",
    ),
    (
        "\\\\map{f}{xs}",
        "\\\\\\\\map{${1:f}}{${2:xs}}",
        true,
        "builtin variadic",
    ),
    (
        "\\\\leftReduce{f}{xs}",
        "\\\\\\\\leftReduce{${1:f}}{${2:xs}}",
        true,
        "builtin variadic",
    ),
    (
        "\\\\rightReduce{f}{xs}",
        "\\\\\\\\rightReduce{${1:f}}{${2:xs}}",
        true,
        "builtin variadic",
    ),
];

/// Inline formulation keywords suggested when typing inside an expression or
/// clause body.
const FORMULATION_KEYWORDS: &[&str] = &[
    "is",
    "is?",
    "as",
    "via",
    "extends",
    "where",
    "suchThat",
    "in",
    "then",
    "else",
    "iff",
    "freshFor",
];

fn group_spec(head: &str) -> Option<&'static GroupSpec> {
    GROUPS.iter().find(|g| g.head == head)
}

/// The ordered section list for any group head, top-level or nested.
fn sections_for(head: &str) -> Option<&'static [Section]> {
    if let Some(g) = group_spec(head) {
        return Some(g.sections);
    }
    NESTED_GROUPS
        .iter()
        .find(|(h, _)| *h == head)
        .map(|(_, s)| *s)
}

/// All top-level group head labels (used when starting a fresh item).
fn top_level_heads() -> impl Iterator<Item = &'static str> {
    GROUPS.iter().map(|g| g.head)
}

/// The group label following a heading — the section name on the next line
/// (e.g. `Declares` for `Declares: R`), or `None` if it is blank/absent.
fn heading_kind(lines: &[&str], heading: usize) -> Option<String> {
    let next = lines.get(heading + 1)?;
    if next.trim().is_empty() {
        return None;
    }
    section_header(next).map(|(_, label)| label.to_string())
}

/// If the text just before the cursor is a `\`-command or `\\`-builtin being
/// typed, return the matching completions; `None` when the cursor is not in a
/// command context (so section / bullet completion can take over).
fn command_completions(before: &str, signatures: &[Signature]) -> Option<Vec<CompletionCandidate>> {
    let typed = command_prefix(before)?;
    let replace_chars = typed.chars().count();

    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for signature in signatures {
        if !signature.text.starts_with(typed) || !seen.insert(signature.text.as_str()) {
            continue;
        }
        candidates.push(CompletionCandidate {
            label: signature.text.clone(),
            insert: signature_to_snippet(&signature.text),
            detail: signature
                .kind
                .clone()
                .unwrap_or_else(|| "command".to_string()),
            snippet: true,
            replace_chars,
            kind: CandidateKind::Command,
        });
    }

    for &(label, insert, snippet, detail) in BUILTIN_COMMANDS {
        if !label.starts_with(typed) || !seen.insert(label) {
            continue;
        }
        candidates.push(CompletionCandidate {
            label: label.to_string(),
            insert: insert.to_string(),
            detail: detail.to_string(),
            snippet,
            replace_chars,
            kind: CandidateKind::Command,
        });
    }

    Some(candidates)
}

/// Optional trailing locator parameters on a `$resource` reference.
const RESOURCE_PARAMS: &[(&str, &str, &str)] = &[
    (":part{1}", ":part{${1:1}}", "resource part"),
    (":chapter{1}", ":chapter{${1:1}}", "resource chapter"),
    (":section{1}", ":section{${1:1}}", "resource section"),
    (":page{1}", ":page{${1:1}}", "resource page"),
    (":offset{1}", ":offset{${1:1}}", "resource page offset"),
];

/// Suggest optional `:part{}`, `:chapter{}`, `:section{}`, `:page{}`, and
/// `:offset{}` parameters when typing `:` after a `$resource` reference.
fn resource_param_completions(
    lines: &[&str],
    line: usize,
    before: &str,
) -> Option<Vec<CompletionCandidate>> {
    let (full_token, start_byte, typed_param) = resource_param_prefix(before)?;
    if start_byte > 0 && before.as_bytes()[start_byte - 1] == b'[' {
        return None;
    }
    if is_inside_quoted_text(lines, line, &before[..start_byte]) {
        return None;
    }

    let already_used = &full_token[..full_token.len() - typed_param.len()];
    let replace_chars = typed_param.chars().count();
    let typed_lower = typed_param.to_ascii_lowercase();
    let candidates = RESOURCE_PARAMS
        .iter()
        .filter(|&&(label, _, _)| {
            let param_prefix = &label[..label.find('{').unwrap_or(label.len()) + 1];
            !already_used.contains(param_prefix)
                && label.to_ascii_lowercase().starts_with(&typed_lower)
        })
        .map(|&(label, insert, detail)| CompletionCandidate {
            label: label.to_string(),
            insert: insert.to_string(),
            detail: detail.to_string(),
            snippet: true,
            replace_chars,
            kind: CandidateKind::Section,
        })
        .collect();
    Some(candidates)
}

/// If `before` ends with `$some.resource:partial` (or `$some.resource:part{1}:partial`),
/// returns `(full_token, token_start_byte, typed_param_starting_with_colon)`.
fn resource_param_prefix(before: &str) -> Option<(&str, usize, &str)> {
    let token_start = before
        .char_indices()
        .rev()
        .find(|&(_, ch)| ch.is_whitespace() || matches!(ch, '"' | '[' | '('))
        .map(|(i, ch)| i + ch.len_utf8())
        .unwrap_or(0);
    let token = &before[token_start..];
    if !token.starts_with('$') || token.len() < 2 {
        return None;
    }
    let colon_idx = token.rfind(':')?;
    let param_tail = &token[colon_idx..];
    // Only complete a parameter name right after `:` (not once `{` is open).
    if !param_tail[1..].chars().all(|ch| ch.is_ascii_alphabetic()) {
        return None;
    }
    let prefix_before_colon = &token[1..colon_idx];
    // Ensure there is a non-empty resource path before the first `:` and no unclosed `{`.
    if prefix_before_colon.is_empty() || prefix_before_colon.starts_with(':') {
        return None;
    }
    let open_count = prefix_before_colon.chars().filter(|&c| c == '{').count();
    let close_count = prefix_before_colon.chars().filter(|&c| c == '}').count();
    if open_count != close_count {
        return None;
    }
    Some((token, token_start, param_tail))
}

/// Suggest `$`-resource references when the cursor is typing a `$...` token
/// outside quoted text and outside a `[$...]` definition heading.
fn resource_completions(
    lines: &[&str],
    line: usize,
    before: &str,
    resources: &[ResourceEntry],
) -> Option<Vec<CompletionCandidate>> {
    let (typed, start_byte) = resource_prefix(before)?;
    // Do not suggest resource references while declaring a new `[$...]` heading.
    if start_byte > 0 && before.as_bytes()[start_byte - 1] == b'[' {
        return None;
    }
    // Do not hijack `$...$` LaTeX math inside quoted prose strings.
    if is_inside_quoted_text(lines, line, &before[..start_byte]) {
        return None;
    }

    let replace_chars = typed.chars().count();
    let typed_lower = typed.to_ascii_lowercase();
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();

    for resource in resources {
        if !resource.name.to_ascii_lowercase().starts_with(&typed_lower)
            || !seen.insert(resource.name.as_str())
        {
            continue;
        }
        candidates.push(CompletionCandidate {
            label: resource.name.clone(),
            insert: resource.name.clone(),
            detail: resource.detail.clone(),
            snippet: false,
            replace_chars,
            kind: CandidateKind::Resource,
        });
    }

    candidates.sort_by(|left, right| left.label.cmp(&right.label));
    Some(candidates)
}

/// The `$`-resource prefix ending at the cursor, returning `(prefix, start_byte)`,
/// or `None` if the cursor is not immediately after a `$` resource token.
fn resource_prefix(before: &str) -> Option<(&str, usize)> {
    for (index, ch) in before.char_indices().rev() {
        if ch == '$' {
            return Some((&before[index..], index));
        }
        if !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '`')) {
            return None;
        }
    }
    None
}

/// Returns true when the cursor position `(line, before_token)` lies inside an
/// open `"` or `"""` text literal within the enclosing top-level item.
fn is_inside_quoted_text(lines: &[&str], line: usize, before_token: &str) -> bool {
    // Walk back to the start of the enclosing top-level item (two consecutive
    // blank lines or start of file).
    let mut start_line = line;
    while start_line > 0 {
        if start_line >= 2
            && lines[start_line - 1].trim().is_empty()
            && lines[start_line - 2].trim().is_empty()
        {
            break;
        }
        start_line -= 1;
    }

    let mut quote_mode: Option<usize> = None; // Some(1) for `"..."`, Some(3) for `"""..."""`
    for row in start_line..=line {
        let slice = if row == line {
            before_token
        } else {
            lines[row]
        };
        let bytes = slice.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match quote_mode {
                None => {
                    // Stop scanning a line at an unquoted `--` comment.
                    if bytes[i] == b'-' && bytes.get(i + 1) == Some(&b'-') {
                        break;
                    }
                    if bytes[i] == b'"' {
                        if bytes.get(i + 1) == Some(&b'"') && bytes.get(i + 2) == Some(&b'"') {
                            quote_mode = Some(3);
                            i += 3;
                        } else {
                            quote_mode = Some(1);
                            i += 1;
                        }
                        continue;
                    }
                    i += 1;
                }
                Some(3) => {
                    if bytes[i] == b'"'
                        && bytes.get(i + 1) == Some(&b'"')
                        && bytes.get(i + 2) == Some(&b'"')
                    {
                        quote_mode = None;
                        i += 3;
                    } else {
                        i += 1;
                    }
                }
                Some(_) => {
                    if bytes[i] == b'"' {
                        quote_mode = None;
                    }
                    i += 1;
                }
            }
        }
    }

    quote_mode.is_some()
}

/// Extracts a concise `"Title (Author)"` or `"Title"` summary from the lines
/// following a `[$...]` `Resource:` heading.
fn extract_resource_detail(lines: &[&str], heading_index: usize) -> String {
    let mut title: Option<String> = None;
    let mut authors: Vec<String> = Vec::new();
    let mut in_author_list = false;

    let mut i = heading_index + 1;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if i + 1 < lines.len() && lines[i + 1].trim().is_empty() {
                break;
            }
            i += 1;
            continue;
        }
        if trimmed.starts_with('[') || trimmed.starts_with("Id:") {
            break;
        }

        if let Some(rest) = trimmed.strip_prefix(". title:") {
            in_author_list = false;
            title = extract_quoted_field_value(lines, i, rest.trim());
        } else if let Some(rest) = trimmed.strip_prefix(". author:") {
            let rest = rest.trim();
            if rest.is_empty() {
                in_author_list = true;
            } else {
                in_author_list = false;
                if let Some(val) = extract_quoted_field_value(lines, i, rest) {
                    authors.push(val);
                }
            }
        } else if in_author_list {
            if let Some(rest) = trimmed.strip_prefix(". ") {
                if let Some(val) = extract_quoted_field_value(lines, i, rest.trim()) {
                    authors.push(val);
                }
            } else {
                in_author_list = false;
            }
        } else if trimmed.starts_with(". ") {
            in_author_list = false;
        }
        i += 1;
    }

    match title {
        Some(t) if !authors.is_empty() => format!("{t} ({})", authors.join(", ")),
        Some(t) => t,
        None => "resource".to_string(),
    }
}

fn extract_quoted_field_value(lines: &[&str], start_line: usize, rest: &str) -> Option<String> {
    let rest = rest.strip_prefix('"')?;
    if let Some(end) = rest.find('"') {
        return Some(rest[..end].trim().to_string());
    }
    let mut parts = vec![rest.trim().to_string()];
    for line in &lines[start_line + 1..] {
        let trimmed = line.trim();
        if let Some(end) = trimmed.find('"') {
            let tail = trimmed[..end].trim();
            if !tail.is_empty() {
                parts.push(tail.to_string());
            }
            break;
        }
        if !trimmed.is_empty() {
            parts.push(trimmed.to_string());
        }
    }
    let joined = parts.join(" ");
    (!joined.is_empty()).then_some(joined)
}

/// The `\`-command or `\\`-builtin fragment ending at the cursor, including the
/// leading `\` or `\\`, or `None` if the run of characters before the cursor is
/// not a command being typed.
fn command_prefix(before: &str) -> Option<&str> {
    for (index, ch) in before.char_indices().rev() {
        if ch == '\\' {
            if index > 0 && before.as_bytes()[index - 1] == b'\\' {
                return Some(&before[index - 1..]);
            }
            return Some(&before[index..]);
        }
        if !is_command_char(ch) {
            return None;
        }
    }
    None
}

/// Suggest inline formulation keywords (`is`, `as`, `via`, ...) when typing a
/// word inside an expression or clause line.
fn formulation_keyword_completions(before: &str) -> Vec<CompletionCandidate> {
    if before.trim().is_empty() {
        return Vec::new();
    }
    let mut start = before.len();
    for (index, ch) in before.char_indices().rev() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '?') {
            start = index;
        } else {
            break;
        }
    }
    let prefix = &before[start..];
    if prefix.is_empty() {
        return Vec::new();
    }
    let replace_chars = prefix.chars().count();
    FORMULATION_KEYWORDS
        .iter()
        .filter(|kw| kw.starts_with(prefix))
        .map(|kw| CompletionCandidate {
            label: (*kw).to_string(),
            insert: (*kw).to_string(),
            detail: "keyword".to_string(),
            snippet: false,
            replace_chars,
            kind: CandidateKind::Section,
        })
        .collect()
}

/// Characters that may appear in a command signature after the leading `\`:
/// name parts, `:` separators, `.` chains, `?` optional markers, and the
/// parentheses of a refined prefix such as `\(injective)::...`.
fn is_command_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, ':' | '.' | '_' | '?' | '(' | ')')
}

/// Turn a signature into an LSP snippet: each top-level `{...}` / `(...)`
/// argument group's contents become a numbered placeholder, so
/// `\function:on{A}:to{B}` yields `\function:on{${1:A}}:to{${2:B}}`.
fn signature_to_snippet(signature: &str) -> String {
    let mut out = String::new();
    let mut placeholder = 1u32;
    let mut chars = signature.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        let close = match ch {
            '{' => Some('}'),
            '(' => Some(')'),
            _ => None,
        };
        if let (Some(close_ch), Some(end)) = (close, matching_delim(signature, index)) {
            let interior = &signature[index + ch.len_utf8()..end];
            out.push(ch);
            if interior.is_empty() {
                out.push_str(&format!("${{{placeholder}}}"));
            } else {
                out.push_str(&format!("${{{placeholder}:{}}}", escape_snippet(interior)));
            }
            out.push(close_ch);
            placeholder += 1;
            while chars.peek().is_some_and(|(next, _)| *next <= end) {
                chars.next();
            }
            continue;
        }
        push_snippet_literal(&mut out, ch);
    }
    out
}

/// Byte index of the delimiter matching the `{`/`(` at byte index `open`,
/// accounting for nesting of the same delimiter; `None` if unbalanced.
fn matching_delim(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let opener = bytes[open];
    let closer = match opener {
        b'{' => b'}',
        b'(' => b')',
        _ => return None,
    };
    let mut depth = 0usize;
    for (index, &byte) in bytes.iter().enumerate().skip(open) {
        if byte == opener {
            depth += 1;
        } else if byte == closer {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

/// Append `ch` to a snippet as a literal, escaping the snippet metacharacters
/// `\`, `$` and `}` so they are not interpreted as tab stops / terminators.
fn push_snippet_literal(out: &mut String, ch: char) {
    if matches!(ch, '\\' | '$' | '}') {
        out.push('\\');
    }
    out.push(ch);
}

/// Escape the snippet metacharacters in placeholder text.
fn escape_snippet(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        push_snippet_literal(&mut out, ch);
    }
    out
}

/// True when everything before the cursor is (indented) `.` optionally
/// followed by an identifier prefix — i.e. an argument bullet being started.
fn is_bullet_prefix(before: &str) -> bool {
    let t = before.trim_start();
    let Some(rest) = t.strip_prefix('.') else {
        return false;
    };
    let rest = rest.trim_start();
    !rest.contains(char::is_whitespace)
        && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn indent_of(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ').count()
}

/// Whether a line is an argument bullet (`. ` marker, possibly indented).
fn is_bullet(line: &str) -> bool {
    let t = line.trim_start();
    t == "." || t.starts_with(". ")
}

/// Parse a leading `name:` token, returning `name`.
fn parse_labeled(s: &str) -> Option<&str> {
    let end = s.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
    if end == 0 || s.as_bytes().get(end) != Some(&b':') {
        return None;
    }
    Some(&s[..end])
}

/// A non-bullet section header like `when:` — returns (indent, label).
fn section_header(line: &str) -> Option<(usize, &str)> {
    if is_bullet(line) {
        return None;
    }
    parse_labeled(line.trim_start()).map(|label| (indent_of(line), label))
}

/// The head of an argument bullet like `. forAll: x` — returns (bullet indent,
/// label). The bullet's sibling sections live at `indent + 2`.
fn bullet_head(line: &str) -> Option<(usize, &str)> {
    if !is_bullet(line) {
        return None;
    }
    let rest = line.trim_start().strip_prefix(". ")?.trim_start();
    parse_labeled(rest).map(|label| (indent_of(line), label))
}

fn candidate(label: &str, detail: String, replace_chars: usize) -> CompletionCandidate {
    CompletionCandidate {
        label: label.to_string(),
        insert: format!("{label}:"),
        detail,
        snippet: false,
        replace_chars,
        kind: CandidateKind::Section,
    }
}

/// Suggest the groups that can start on an argument bullet, based on the
/// enclosing section.
fn bullet_completions(lines: &[&str], line: usize, before: &str) -> Vec<CompletionCandidate> {
    let bullet_indent = indent_of(before);
    let prefix = before.trim_start().trim_start_matches('.').trim_start();
    let replace_chars = prefix.chars().count();

    // Find the section that owns this bullet: the nearest non-bullet header
    // above at the same-or-shallower indent (stopping at an item boundary).
    let mut owner: Option<(&str, usize)> = None;
    for i in (0..line).rev() {
        let l = lines[i];
        if l.trim().is_empty() {
            break;
        }
        if let Some((indent, label)) = section_header(l) {
            if indent <= bullet_indent {
                owner = Some((label, indent));
                break;
            }
        } else if let Some((indent, label)) = bullet_head(l) {
            if indent < bullet_indent {
                owner = Some((label, indent));
                break;
            }
        }
    }

    let (starters, kind): (Vec<&str>, &str) = match owner {
        Some((section, _)) if item_starters(section).is_some() => {
            (item_starters(section).unwrap().to_vec(), section)
        }
        Some((section, owner_indent)) if CLAUSE_SECTIONS.contains(&section) => {
            let mut list = CLAUSE_STARTERS.to_vec();
            if matches!(section, "expresses" | "satisfies" | "that")
                || (section == "then" && owner_indent == 0)
            {
                list.push("forArbitrary");
            }
            (list, "clause")
        }
        // Unknown / non-clause section: clause groups are the common default.
        _ => (CLAUSE_STARTERS.to_vec(), "clause"),
    };

    starters
        .into_iter()
        .filter(|s| s.starts_with(prefix))
        .map(|s| {
            let detail = if kind == "clause" {
                "clause group".to_string()
            } else {
                format!("{kind} group")
            };
            candidate(s, detail, replace_chars)
        })
        .collect()
}

/// Suggest the next section(s) for the group enclosing the cursor, at any
/// indentation level.
fn section_completions(lines: &[&str], line: usize, before: &str) -> Vec<CompletionCandidate> {
    let indent = indent_of(before);
    let prefix = before.trim_start();
    // Only a bare indent or a partial section name is a section context.
    if !prefix
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Vec::new();
    }
    let replace_chars = prefix.chars().count();

    let (head, present_above, present_all) = if indent == 0 {
        gather_top_level(lines, line)
    } else {
        gather_nested(lines, line, indent)
    };

    // No recognised group. At column 0 this is the start of a new item, so
    // offer the top-level group heads; nested contexts stay silent.
    let Some(head) = head.filter(|h| sections_for(h).is_some()) else {
        if indent == 0 {
            return top_level_heads()
                .filter(|h| h.starts_with(prefix))
                .map(|h| candidate(h, "group".to_string(), replace_chars))
                .collect();
        }
        return Vec::new();
    };
    let has_relation_endpoint = |name: &str| present_all.contains(&name);
    let relation_shape_chosen = head == "Relation"
        && ["between", "and", "from", "to"]
            .iter()
            .any(|name| has_relation_endpoint(name));
    let views_shape_chosen = head == "Views"
        && ["between", "and", "from", "to"]
            .iter()
            .any(|name| has_relation_endpoint(name));
    let sections = if head == "have" && indent > 0 {
        let mut parent_owner = None;
        for i in (0..line).rev() {
            let l = lines[i];
            if l.trim().is_empty() {
                break;
            }
            if let Some((sec_indent, label)) = section_header(l) {
                if sec_indent < indent {
                    parent_owner = Some(label);
                    break;
                }
            } else if let Some((b_indent, label)) = bullet_head(l)
                && b_indent + 2 < indent
            {
                parent_owner = Some(label);
                break;
            }
        }
        match parent_owner {
            Some("justification") => &[
                ("have", true),
                ("for", false),
                ("by", false),
                ("because", false),
            ][..],
            Some("because") => &[("have", true), ("by", false), ("because", false)][..],
            _ => sections_for(head).unwrap(),
        }
    } else if head == "for" && indent > 0 {
        let mut parent_owner = None;
        for i in (0..line).rev() {
            let l = lines[i];
            if l.trim().is_empty() {
                break;
            }
            if let Some((sec_indent, label)) = section_header(l) {
                if sec_indent < indent {
                    parent_owner = Some(label);
                    break;
                }
            } else if let Some((b_indent, label)) = bullet_head(l)
                && b_indent + 2 < indent
            {
                parent_owner = Some(label);
                break;
            }
        }
        match parent_owner {
            Some("properties") => &[("for", true), ("has", true)][..],
            _ => sections_for(head).unwrap(),
        }
    } else if head == "Relation"
        && ["from", "to"]
            .iter()
            .any(|name| has_relation_endpoint(name))
    {
        RELATION_DIRECTED
    } else if head == "Views"
        && ["between", "and"]
            .iter()
            .any(|name| has_relation_endpoint(name))
    {
        VIEWS_BIDIRECTIONAL
    } else {
        sections_for(head).unwrap()
    };

    // Anchor on the last present section above the cursor.
    let last_idx = present_above
        .iter()
        .filter_map(|p| sections.iter().position(|(n, _)| n == p))
        .max();

    let mut candidates: Vec<_> = sections
        .iter()
        .enumerate()
        .filter(|(idx, (name, _))| match last_idx {
            Some(last) => *idx > last && !present_all.contains(name),
            None => !present_all.contains(name),
        })
        .filter(|(_, (name, _))| name.starts_with(prefix))
        .map(|(_, (name, required))| {
            let req = if *required { "required" } else { "optional" };
            candidate(name, format!("{req} section of {head}"), replace_chars)
        })
        .collect();

    // Until an endpoint spelling chooses a Relation shape, offer `from:` as
    // the directed counterpart to the undirected `between:` suggestion.
    if head == "Relation"
        && !relation_shape_chosen
        && "from".starts_with(prefix)
        && !present_all.contains(&"from")
    {
        candidates.push(candidate(
            "from",
            "required section of Relation".to_string(),
            replace_chars,
        ));
    }
    if head == "Views"
        && !views_shape_chosen
        && "between".starts_with(prefix)
        && !present_all.contains(&"between")
    {
        candidates.push(candidate(
            "between",
            "required section of Views".to_string(),
            replace_chars,
        ));
    }
    candidates
}

/// Gather the enclosing top-level (column 0) group: its head and the section
/// labels present above / anywhere in the item (bounded by blank lines).
fn gather_top_level<'a>(
    lines: &[&'a str],
    line: usize,
) -> (Option<&'a str>, Vec<&'a str>, Vec<&'a str>) {
    let mut start = line;
    while start > 0 && !lines[start - 1].trim().is_empty() {
        start -= 1;
    }
    let mut present_all = Vec::new();
    let mut present_above = Vec::new();
    let mut head = None;
    for (i, l) in lines.iter().enumerate().skip(start) {
        if l.trim().is_empty() {
            if i >= line {
                break;
            }
            continue;
        }
        if let Some((0, label)) = section_header(l) {
            if head.is_none() {
                head = Some(label);
            }
            present_all.push(label);
            if i < line {
                present_above.push(label);
            }
        }
    }
    (head, present_above, present_all)
}

/// Gather the enclosing nested group for a cursor at `indent` (>= 2): its head
/// (on a `. ` bullet at `indent - 2`) and the sibling sections at `indent`.
fn gather_nested<'a>(
    lines: &[&'a str],
    line: usize,
    indent: usize,
) -> (Option<&'a str>, Vec<&'a str>, Vec<&'a str>) {
    let parent = indent.checked_sub(2);
    let mut present_above = Vec::new();
    let mut head = None;
    for i in (0..line).rev() {
        let l = lines[i];
        if l.trim().is_empty() {
            break;
        }
        let ind = indent_of(l);
        if ind > indent {
            continue; // deeper nested content
        }
        if ind == indent {
            if is_bullet(l) {
                continue; // content inside the current nested section
            }
            if let Some((_, label)) = section_header(l) {
                present_above.push(label);
            }
            continue;
        }
        if Some(ind) == parent {
            if let Some((_, label)) = bullet_head(l) {
                head = Some(label);
                present_above.push(label); // the head is the first section
            }
            break;
        }
        break; // shallower line: group boundary
    }

    // Sections below the cursor (for de-duplication) until the group ends.
    let mut present_all = present_above.clone();
    for l in lines.iter().skip(line + 1) {
        if l.trim().is_empty() {
            break;
        }
        let ind = indent_of(l);
        if ind > indent {
            continue;
        }
        if ind == indent {
            if is_bullet(l) {
                continue;
            }
            if let Some((_, label)) = section_header(l) {
                present_all.push(label);
            }
            continue;
        }
        break;
    }
    (head, present_above, present_all)
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// Convenience wrapper that sources command signatures from `text` itself,
    /// as the single-document case does.
    fn complete(text: &str, line: usize, character: usize) -> Vec<CompletionCandidate> {
        complete_with_signatures_and_resources(
            text,
            line,
            character,
            &collect_signatures(text),
            &[],
        )
    }

    fn labels(cands: &[CompletionCandidate]) -> Vec<String> {
        cands.iter().map(|c| c.label.clone()).collect()
    }

    #[test]
    fn next_section_after_defines_head() {
        let text = "[\\f]\nDefines: f(x)\n\nId: \"x\"";
        // cursor on the blank line 2 (0-based), column 0
        let got = labels(&complete(text, 2, 0));
        assert_eq!(got.first().map(String::as_str), Some("abstractly"));
        assert!(got.contains(&"using".to_string()));
        assert!(got.contains(&"when".to_string()));
        assert!(got.contains(&"specifies".to_string()));
        assert!(got.contains(&"Appendix".to_string()));
        // the head itself is not re-offered
        assert!(!got.contains(&"Defines".to_string()));
    }

    #[test]
    fn next_section_skips_already_present() {
        let text = "Defines: f\nwhen: x\n\n";
        let got = labels(&complete(text, 2, 0));
        assert!(!got.contains(&"using".to_string())); // using is before when
        assert!(!got.contains(&"when".to_string())); // already present
        assert!(got.contains(&"expresses".to_string()));
        assert!(got.contains(&"Appendix".to_string()));
    }

    #[test]
    fn refines_offers_specifies_instead_of_extends() {
        let text = "Refines: f\n\n";
        let got = labels(&complete(text, 1, 0));
        assert!(got.contains(&"specifies".to_string()));
        assert!(!got.contains(&"extends".to_string()));
    }

    #[test]
    fn theorem_requires_then() {
        let text = "Theorem:\ngiven: x\n\n";
        let got = labels(&complete(text, 2, 0));
        assert!(got.contains(&"then".to_string()));
        assert!(got.contains(&"where".to_string()));
    }

    #[test]
    fn theorem_offers_proof_but_axiom_does_not() {
        let theorem = labels(&complete("Theorem:\nthen: x = x\n\n", 2, 0));
        assert!(theorem.contains(&"Proof".to_string()));

        let axiom = labels(&complete("Axiom:\nthen: x = x\n\n", 2, 0));
        assert!(!axiom.contains(&"Proof".to_string()));
    }

    #[test]
    fn relation_offers_both_endpoint_shapes_before_one_is_chosen() {
        let got = labels(&complete("Relation:\n\n", 1, 0));
        assert!(got.contains(&"between".to_string()));
        assert!(got.contains(&"from".to_string()));
    }

    #[test]
    fn directed_relation_offers_to_but_not_undirected_endpoints() {
        let got = labels(&complete("Relation:\nfrom: a is \\real\n\n", 2, 0));
        assert!(got.contains(&"to".to_string()));
        assert!(!got.contains(&"between".to_string()));
        assert!(!got.contains(&"and".to_string()));
    }

    #[test]
    fn bullet_in_clause_section_suggests_clause_groups() {
        let text = "Theorem:\nthen:\n. ";
        let got = labels(&complete(text, 2, 2));
        assert!(got.contains(&"forAll".to_string()));
        assert!(got.contains(&"exists".to_string()));
        assert!(got.contains(&"let".to_string()));
        assert!(got.contains(&"if".to_string()));
        assert!(got.contains(&"have".to_string()));
        assert!(!got.contains(&"given".to_string()));
        assert!(!got.contains(&"iff".to_string()));
    }

    #[test]
    fn bullet_in_documented_suggests_item_groups() {
        let text = "Defines: f\nAppendix:\n. ";
        let got = labels(&complete(text, 2, 2));
        assert!(got.contains(&"written".to_string()));
        assert!(got.contains(&"called".to_string()));
        assert!(!got.contains(&"forAll".to_string()));
    }

    #[test]
    fn bullet_prefix_filters() {
        let text = "Theorem:\nthen:\n. fo";
        let got = labels(&complete(text, 2, 4));
        assert_eq!(got, vec!["forAll".to_string(), "forArbitrary".to_string()]);
    }

    #[test]
    fn nested_bullet_uses_inner_section() {
        // `. existsUnique` under an indented `then:` should still see clauses.
        let text = "Theorem:\nthen:\n. forAll: x\n  then:\n  . ";
        let got = labels(&complete(text, 4, 4));
        assert!(got.contains(&"exists".to_string()));
        assert!(got.contains(&"forAll".to_string()));
    }

    #[test]
    fn next_section_inside_forall_clause() {
        // Cursor indented under `. forAll:` should offer forAll's remaining
        // sections (`where`, `then`).
        let text = "Theorem:\nthen:\n. forAll: x\n  ";
        let got = labels(&complete(text, 3, 2));
        assert!(got.contains(&"where".to_string()));
        assert!(got.contains(&"then".to_string()));
        assert!(!got.contains(&"forAll".to_string())); // head not re-offered
    }

    #[test]
    fn next_section_inside_forall_skips_present() {
        let text = "Theorem:\nthen:\n. forAll: x\n  where: y\n  ";
        let got = labels(&complete(text, 4, 2));
        assert_eq!(got, vec!["then".to_string()]);
    }

    #[test]
    fn next_section_inside_let_clause() {
        let text = "Theorem:\nthen:\n. let: n is \\natural\n  ";
        let got = labels(&complete(text, 3, 2));
        assert!(got.contains(&"where".to_string()));
        assert!(got.contains(&"then".to_string()));
    }

    #[test]
    fn next_section_inside_let_skips_present_where() {
        let text = "Theorem:\nthen:\n. let: n is \\natural\n  where: n = n\n  ";
        let got = labels(&complete(text, 4, 2));
        assert_eq!(got, vec!["then".to_string()]);
    }

    #[test]
    fn next_section_inside_have_clause() {
        let text = "Theorem:\nthen:\n. have:\n  . x = x\n  ";
        let got = labels(&complete(text, 4, 2));
        assert_eq!(got, vec!["iff".to_string()]);
    }

    #[test]
    fn next_section_inside_deep_nested_group() {
        // existsUnique nested two levels deep -> offer `suchThat`.
        let text = "Theorem:\nthen:\n. forAll: x\n  then:\n  . existsUnique: y\n    ";
        let got = labels(&complete(text, 5, 4));
        assert_eq!(got, vec!["suchThat".to_string()]);
    }

    #[test]
    fn next_section_inside_documented_item_group() {
        // A `. from:` item group under Enables offers its `capability`/`as`/...
        let text = "Defines: f\nEnables:\n. from: $x\n  ";
        let got = labels(&complete(text, 3, 2));
        assert!(got.contains(&"capability".to_string()));
        assert!(got.contains(&"as".to_string()));
        assert!(got.contains(&"written".to_string()));
    }

    #[test]
    fn nested_prefix_filter() {
        let text = "Theorem:\nthen:\n. forAll: x\n  th";
        let got = labels(&complete(text, 3, 4));
        assert_eq!(got, vec!["then".to_string()]);
    }

    #[test]
    fn empty_item_offers_group_heads() {
        let text = "";
        let got = labels(&complete(text, 0, 0));
        assert!(got.contains(&"Defines".to_string()));
        assert!(got.contains(&"Theorem".to_string()));
        assert!(got.contains(&"Conjecture".to_string()));
        assert!(got.contains(&"Text".to_string()));
        assert!(!got.contains(&"Corollary".to_string()));
    }

    #[test]
    fn group_head_prefix_filter() {
        let text = "Def";
        let got = labels(&complete(text, 0, 3));
        assert_eq!(got, vec!["Defines".to_string()]);
    }

    #[test]
    fn command_completion_offers_signature_with_placeholders() {
        // A heading declares `\function:on{A}:to{B}`; typing `\f` offers it as a
        // snippet whose placeholders are the parameter names A and B.
        let text = "[\\function:on{A}:to{B}]\nDeclares: f\n\n\\f";
        let got = complete(text, 3, 2);
        assert_eq!(got.len(), 1);
        let candidate = &got[0];
        assert_eq!(candidate.label, "\\function:on{A}:to{B}");
        // The leading `\` is escaped to `\\` for the snippet engine; `{A}`/`{B}`
        // become numbered placeholders.
        assert_eq!(candidate.insert, "\\\\function:on{${1:A}}:to{${2:B}}");
        assert!(candidate.snippet);
        assert_eq!(candidate.replace_chars, 2);
        assert_eq!(candidate.kind, CandidateKind::Command);
        assert_eq!(candidate.detail, "Declares");
    }

    #[test]
    fn command_completion_prefix_filters() {
        let text = "[\\relation:on{X}]\nDeclares: R\n\
                    [\\function:on{A}:to{B}]\nDeclares: f\n\n\\rel";
        let got = labels(&complete(text, 5, 4));
        assert_eq!(got, vec!["\\relation:on{X}".to_string()]);
    }

    #[test]
    fn command_completion_backslash_offers_all() {
        let text = "[\\domain{R}]\nDefines: D\n[\\range{R}]\nDefines: N\n\n\\";
        let got = labels(&complete(text, 5, 1));
        assert!(got.contains(&"\\domain{R}".to_string()));
        assert!(got.contains(&"\\range{R}".to_string()));
        assert!(got.contains(&"\\\\statement".to_string()));
        assert!(got.contains(&"\\\\forAll{x}:where{P}:then{Q}".to_string()));
    }

    #[test]
    fn builtin_double_backslash_completion() {
        let text = "[\\domain{R}]\nDefines: D\n\n\\\\";
        let all_builtins = labels(&complete(text, 3, 2));
        assert!(all_builtins.contains(&"\\\\abstract".to_string()));
        assert!(all_builtins.contains(&"\\\\statement".to_string()));
        assert!(all_builtins.contains(&"\\\\forAll{x}:where{P}:then{Q}".to_string()));
        assert!(!all_builtins.contains(&"\\domain{R}".to_string()));

        let text_filtered = "Declares: X\n. \\\\fo";
        let items = complete(text_filtered, 1, 6);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "\\\\forAll{x}:where{P}:then{Q}");
        assert_eq!(items[0].replace_chars, 4);
        assert!(items[0].snippet);
    }

    #[test]
    fn declares_blank_next_line_offers_all_sections() {
        let text = "Declares:\n";
        let got = labels(&complete(text, 1, 0));
        assert_eq!(
            got,
            vec![
                "using",
                "when",
                "extends",
                "specifies",
                "satisfies",
                "Requires",
                "Enables",
                "Appendix",
                "Id",
            ]
        );
    }

    #[test]
    fn theorem_offers_then_after_where_without_such_that() {
        let text = "Theorem:\ngiven: X\nwhere: X is \\set\n";
        let got = labels(&complete(text, 3, 0));
        assert!(!got.contains(&"suchThat".to_string()));
        assert!(got.contains(&"then".to_string()));
    }

    #[test]
    fn resource_bullet_offers_resource_fields() {
        let text = "Resource:\n. ";
        let got = labels(&complete(text, 1, 2));
        assert!(got.contains(&"title".to_string()));
        assert!(got.contains(&"author".to_string()));
        assert!(got.contains(&"url".to_string()));
    }

    #[test]
    fn inline_formulation_keyword_completion() {
        let text = "Declares: X\nwhen:\n. X i";
        let got = labels(&complete(text, 2, 5));
        assert!(got.contains(&"is".to_string()));
        assert!(got.contains(&"is?".to_string()));
        assert!(got.contains(&"in".to_string()));
    }

    #[test]
    fn command_completion_dedupes_repeated_signatures() {
        let text = "[\\set]\nDeclares: X\n[\\set]\nStates:\n\n\\se";
        assert_eq!(complete(text, 5, 3).len(), 1);
    }

    #[test]
    fn command_context_yields_no_section_completions() {
        // In a `\`-context with no matching signature nothing is offered, rather
        // than falling through to section suggestions.
        let text = "Defines: f\n\\zz";
        assert!(complete(text, 1, 3).is_empty());
    }

    #[test]
    fn signature_snippet_conversion() {
        assert_eq!(signature_to_snippet("\\domain{R}"), "\\\\domain{${1:R}}");
        assert_eq!(signature_to_snippet("\\emptyset"), "\\\\emptyset");
        assert_eq!(
            signature_to_snippet("\\restriction:of{f}:to{C}"),
            "\\\\restriction:of{${1:f}}:to{${2:C}}"
        );
    }

    #[test]
    fn collect_signatures_reads_headings() {
        let text = "[\\domain{R}]\nDefines: D is \\set\n\nText: hi";
        let signatures = collect_signatures(text);
        assert_eq!(signatures.len(), 1);
        assert_eq!(signatures[0].text, "\\domain{R}");
        assert_eq!(signatures[0].kind.as_deref(), Some("Defines"));
    }

    #[test]
    fn collect_resources_reads_headings_and_details() {
        let text = r#"[$ahlfors.1979]
Resource:
. title: "Complex Analysis: An Introduction to the Theory of Analytic
  Functions of One Complex Variable"
. author: "Lars V. Ahlfors"
. year: "1979"


[$stein.shakarchi.2005]
Resource:
. title: "Real Analysis"
. author:
  . "Elias M. Stein"
  . "Rami Shakarchi"
. year: "2005"
"#;
        let resources = collect_resources(text);
        assert_eq!(resources.len(), 2);
        assert_eq!(resources[0].name, "$ahlfors.1979");
        assert_eq!(
            resources[0].detail,
            "Complex Analysis: An Introduction to the Theory of Analytic Functions of One Complex Variable (Lars V. Ahlfors)"
        );
        assert_eq!(resources[1].name, "$stein.shakarchi.2005");
        assert_eq!(
            resources[1].detail,
            "Real Analysis (Elias M. Stein, Rami Shakarchi)"
        );
    }

    #[test]
    fn resource_completion_offers_matching_resources_on_dollar_and_prefix() {
        let resources = vec![
            ResourceEntry {
                name: "$ahlfors.1979".to_string(),
                detail: "Complex Analysis (Lars V. Ahlfors)".to_string(),
            },
            ResourceEntry {
                name: "$enderton.1977".to_string(),
                detail: "Elements of Set Theory (Herbert B. Enderton)".to_string(),
            },
        ];

        let text = "Theorem:\nthen: x = x\nAppendix:\n. references:\n  . $";
        let all = complete_with_signatures_and_resources(text, 4, 5, &[], &resources);
        assert_eq!(labels(&all), vec!["$ahlfors.1979", "$enderton.1977"]);
        assert_eq!(all[0].kind, CandidateKind::Resource);
        assert_eq!(all[0].replace_chars, 1);
        assert!(!all[0].snippet);

        let text_prefix = "Theorem:\nthen: x = x\nAppendix:\n. references:\n  . $ahl";
        let filtered = complete_with_signatures_and_resources(text_prefix, 4, 8, &[], &resources);
        assert_eq!(labels(&filtered), vec!["$ahlfors.1979"]);
        assert_eq!(filtered[0].replace_chars, 4);
        assert_eq!(filtered[0].insert, "$ahlfors.1979");
        assert_eq!(filtered[0].detail, "Complex Analysis (Lars V. Ahlfors)");

        let text_entry = "Theorem:\nthen: x = x\nAppendix:\n. references:\n  . for: \"x\"\n    entry: $end";
        let entry_filtered =
            complete_with_signatures_and_resources(text_entry, 5, 15, &[], &resources);
        assert_eq!(labels(&entry_filtered), vec!["$enderton.1977"]);
        assert_eq!(entry_filtered[0].replace_chars, 4);
    }

    #[test]
    fn resource_completion_does_not_trigger_inside_quoted_math_or_resource_headings() {
        let resources = vec![ResourceEntry {
            name: "$ahlfors.1979".to_string(),
            detail: "Complex Analysis".to_string(),
        }];

        // Inline LaTeX math inside a Text item
        let prose = "Text: \"Let $ahl";
        assert!(complete_with_signatures_and_resources(prose, 0, 15, &[], &resources).is_empty());

        // Multiline quoted description
        let multiline_desc = "Defines: x\nAppendix:\n. description: \"For all\n  $ahl";
        assert!(
            complete_with_signatures_and_resources(multiline_desc, 3, 6, &[], &resources)
                .is_empty()
        );

        // Declaring a new resource heading `[$...]`
        let heading = "[$ahl";
        assert!(complete_with_signatures_and_resources(heading, 0, 5, &[], &resources).is_empty());
    }

    #[test]
    fn resource_param_completion_offers_unused_optional_params() {
        let text = "Theorem:\nthen: x = x\nAppendix:\n. references:\n  . $enderton.1977:";
        let all = complete_with_signatures_and_resources(text, 4, 19, &[], &[]);
        assert_eq!(
            labels(&all),
            vec![
                ":part{1}",
                ":chapter{1}",
                ":section{1}",
                ":page{1}",
                ":offset{1}",
            ]
        );
        assert_eq!(all[1].replace_chars, 1);
        assert!(all[1].snippet);
        assert_eq!(all[1].insert, ":chapter{${1:1}}");

        let chained =
            "Theorem:\nthen: x = x\nAppendix:\n. references:\n  . $enderton.1977:part{1}:ch";
        let filtered = complete_with_signatures_and_resources(chained, 4, 29, &[], &[]);
        assert_eq!(labels(&filtered), vec![":chapter{1}"]);
        assert_eq!(filtered[0].replace_chars, 3);

        // Already-used `:part{1}` is not re-offered
        let after_part =
            "Theorem:\nthen: x = x\nAppendix:\n. references:\n  . $enderton.1977:part{1}:";
        let remaining = complete_with_signatures_and_resources(after_part, 4, 27, &[], &[]);
        assert!(!labels(&remaining).contains(&":part{1}".to_string()));
        assert!(labels(&remaining).contains(&":chapter{1}".to_string()));
        assert!(labels(&remaining).contains(&":section{1}".to_string()));
    }

    #[test]
    fn completions_include_symbol_value_builtins_and_fresh_for_keyword() {
        let builtins = complete("Declares: X\n. \\\\", 1, 4);
        let builtin_labels = labels(&builtins);
        assert!(builtin_labels.contains(&"\\\\symbol".to_string()));
        assert!(builtin_labels.contains(&"\\\\symbol:for{x}".to_string()));
        assert!(builtin_labels.contains(&"\\\\value:for{xs}".to_string()));
        assert!(builtin_labels.contains(&"\\\\symbolicForm".to_string()));
        assert!(builtin_labels.contains(&"\\\\symbolicForm:of{e}".to_string()));

        let kw = complete("Theorem:\nthen: xs fresh", 1, 14);
        assert!(labels(&kw).contains(&"freshFor".to_string()));
    }

    #[test]
    fn for_arbitrary_only_completed_in_allowed_body_sections() {
        for section in ["expresses", "satisfies", "that", "then"] {
            let text = format!("Theorem:\n{section}:\n. ");
            let got = labels(&complete(&text, 2, 2));
            assert!(
                got.contains(&"forArbitrary".to_string()),
                "expected `forArbitrary` inside top-level `{section}:`, got {got:?}"
            );
        }

        // Disallowed inside nested `then:`, `where:`, `when:`, `if:`
        for (text, line, col) in [
            ("Theorem:\nthen:\n. forAll: x\n  then:\n  . ", 4, 4),
            ("Theorem:\nwhere:\n. ", 2, 2),
            ("Defines: y\nwhen:\n. ", 2, 2),
            ("Theorem:\nthen:\n. if: P\n  then:\n  . ", 4, 4),
        ] {
            let got = labels(&complete(text, line, col));
            assert!(
                !got.contains(&"forArbitrary".to_string()),
                "did not expect `forArbitrary` in `{text}`, got {got:?}"
            );
        }

        // Next sections inside a `forArbitrary:` group are `where` and `then`.
        let text = "Defines: C\nexpresses:\n. forArbitrary: U is \\set\n  ";
        let got = labels(&complete(text, 3, 2));
        assert!(got.contains(&"where".to_string()));
        assert!(got.contains(&"then".to_string()));
    }
}
