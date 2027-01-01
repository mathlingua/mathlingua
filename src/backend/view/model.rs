use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CollectionView {
    pub title: String,
    pub directories: Vec<DirectoryView>,
    pub files: Vec<FileView>,
    /// Rendered items of the collection's optional root `content/_preface_.mlg`,
    /// shown on the cover page beneath the collection title. Empty when absent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preface: Vec<GroupView>,
    /// Original MathLingua source for the collection root's preface, if one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preface_source: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DirectoryView {
    pub path: String,
    pub title: Option<String>,
    /// Rendered items of the directory's optional `_preface_.mlg`, shown on the
    /// section page beneath the title. Empty when the directory has no preface.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preface: Vec<GroupView>,
    /// Original MathLingua source for the directory's preface, if one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preface_source: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileView {
    pub path: String,
    pub title: Option<String>,
    pub source: String,
    pub items: Vec<GroupView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GroupView {
    pub id: String,
    pub kind: String,
    pub definition_keys: Vec<String>,
    pub heading: Option<String>,
    pub heading_latex: Option<String>,
    /// The `name ::= …` destructuring of each destructured header parameter (e.g.
    /// `H ::= (X', *', e')`), rendered as LaTeX and shown as lines beneath the
    /// title so the title itself can use the plain parameter names. Empty for a
    /// group with no destructured parameters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameter_destructurings: Vec<String>,
    pub body_text: Option<String>,
    /// Optional rendered Markdown-with-LaTeX prose from `Appendix: . description:`,
    /// attached to the card itself so inline preview cards can reveal it on demand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description_text: Option<String>,
    /// Markdown-with-LaTeX proof prose rendered after, rather than inside, the
    /// theorem card. Absent for items without a `Proof:` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_text: Option<String>,
    /// Source-like rendering of the theorem's `Proof:` section for the prose
    /// proof source toggle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_source: Option<String>,
    pub page: Option<PageView>,
    pub source: String,
    /// True when the item's `Appendix: . justification:` contains one or more
    /// `. unverified:` steps so the viewer can render a visible warning badge.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_unverified_justifications: bool,
    pub sections: Vec<SectionView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PageView {
    pub kind: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SectionView {
    pub label: String,
    pub inline_argument: Option<String>,
    pub inline_latex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_reference: Option<InlineReferenceView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inline_type_info: Vec<TypeEntryView>,
    pub arguments: Vec<ArgumentView>,
}

/// A resolved inline `$resource` or `@person`/author citation attached directly
/// to a section header (e.g. `entry: $some.book:page{4}`, `author: "Euclid"`,
/// or `discoverer: "@ada"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InlineReferenceView {
    /// Original citation source, without optional quotes.
    pub source: String,
    /// Human-readable display label.
    pub text: String,
    /// Optional external URL (such as a PDF page link for resources).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// Definition key resolving to the target `Resource:` or `Person:` card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_key: Option<String>,
}

/// One expression or subexpression and the types resolved for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TypeEntryView {
    pub depth: usize,
    pub text: String,
    pub types: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ArgumentView {
    Formulation {
        text: String,
        latex: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        type_info: Vec<TypeEntryView>,
        /// The `[:label:]` of a labeled specification (e.g. `1` for `(.….)[:1:]`),
        /// rendered as a right-justified tag beside the formulation. `None` for an
        /// ordinary formulation.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// The `(:label:)` citation of a referenced specification, rendered
        /// beside the formulation. `None` for an unreferenced formulation.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference_label: Option<String>,
    },
    Text {
        text: String,
        latex: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Reference {
        /// Original `$resource[:page{n}]` or `@person`/author source, without optional quotes.
        source: String,
        /// Resolved resource title with its authors, person name, or source when unresolved.
        text: String,
        /// Resource URL, adjusted to the requested physical PDF page when possible.
        href: Option<String>,
        /// Definition key resolving to the target `Resource:` or `Person:` card.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference_key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Group {
        heading: Option<String>,
        sections: Vec<SectionView>,
    },
}
