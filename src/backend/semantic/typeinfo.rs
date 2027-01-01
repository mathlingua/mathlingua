//! Per-line type information collected as a by-product of the type check.
//!
//! The checker walks a document once, proving facts about every expression it
//! visits.  Those facts are exactly what an editor wants to show for the line
//! the cursor is on, but the walk normally discards them.  A [`TypeRecorder`]
//! installed on the [`SignatureRegistry`] keeps them.
//!
//! Formulation ASTs carry no source positions — the formulation parser splits
//! substrings and gives every node a span relative to its own slice — so a
//! recorded expression cannot be mapped back to a row by its span.  Instead the
//! recorder is seeded from the proto parse, which *does* know the row of every
//! formulation: each row's text is parsed on its own and the resulting AST is
//! matched against the walk's expressions by structural equality.  Both sides
//! parse the same text with the same parser, so the match is exact.
use super::*;
use std::cell::{OnceCell, RefCell};
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;
use crate::frontend::formulation::parse_refined_declaration_statement;

thread_local! {
    /// Per-worker-thread active type recorder used during type-info passes.
    /// Keeping this thread-local rather than on `SignatureRegistry` allows
    /// `SignatureRegistry` to be `Sync` for multi-threaded `rayon` checking.
    static ACTIVE_TYPE_RECORDER: RefCell<Option<TypeRecorder>> = const { RefCell::new(None) };
}

/// Runs `f` with `recorder` installed in the current thread's active type
/// recorder slot, restoring any previous slot even on unwind.
pub(super) fn with_thread_type_recorder<R>(
    recorder: Option<TypeRecorder>,
    f: impl FnOnce() -> R,
) -> (R, Option<TypeRecorder>) {
    struct Guard {
        previous: Option<TypeRecorder>,
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            let prev = self.previous.take();
            ACTIVE_TYPE_RECORDER.with(|slot| {
                *slot.borrow_mut() = prev;
            });
        }
    }

    let previous = ACTIVE_TYPE_RECORDER.with(|slot| slot.borrow_mut().replace_with_opt(recorder));
    let guard = Guard { previous };
    let result = f();
    let finished = ACTIVE_TYPE_RECORDER.with(|slot| slot.borrow_mut().take());
    drop(guard);
    (result, finished)
}

trait OptionReplaceExt<T> {
    fn replace_with_opt(&mut self, value: Option<T>) -> Option<T>;
}

impl<T> OptionReplaceExt<T> for Option<T> {
    fn replace_with_opt(&mut self, value: Option<T>) -> Option<T> {
        std::mem::replace(self, value)
    }
}

pub(super) fn with_active_type_recorder<R>(f: impl FnOnce(&mut TypeRecorder) -> R) -> Option<R> {
    ACTIVE_TYPE_RECORDER.with(|slot| slot.borrow_mut().as_mut().map(f))
}

/// One expression, sub-expression, or statement resolved on a source line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeEntry {
    /// Nesting depth beneath the line's outermost formulation, so a renderer can
    /// indent sub-expressions under the expression that contains them.
    pub depth: usize,
    /// The (sub)expression itself. The outermost entry echoes the source text
    /// verbatim; nested entries are rendered from the AST.
    pub text: String,
    /// The resolved types, already deduplicated and sorted. Empty when the
    /// checker knows nothing about the expression.
    pub types: Vec<String>,
}

/// Zero-based source row to the entries resolved on it. Rows carrying no
/// formulation the checker reached are absent rather than present and empty.
pub type DocumentTypeInfo = BTreeMap<usize, Vec<TypeEntry>>;

/// Per-line type information for every checked source file, keyed by its path.
pub type CollectionTypeInfo = BTreeMap<PathBuf, DocumentTypeInfo>;

/// A line the walk has reached, whose entries are yet to be filed.
pub(super) struct Claim {
    row: usize,
    /// The line's source text, used as the outermost entry's label.
    pub(super) text: String,
}

/// Collects the resolved type of every expression on the lines it was seeded
/// with, while the type checker walks a document.
///
/// The checker reaches a line's formulation through several paths — a `satisfies:`
/// clause is checked, a `when:` clause is assumed — and only some of those
/// recurse into every sub-expression. So the recorder deals only in whole lines:
/// a path that reaches a line claims it, then records the line's entire
/// expression tree in one go against the context in force there.
pub(super) struct TypeRecorder {
    targets: Vec<Target>,
    /// Index slice `[item_start..item_end]` within `targets` covering the
    /// top-level item currently being walked (computed once per item via binary
    /// search on `targets`, which is sorted by `row`).
    item_start: usize,
    item_end: usize,
    info: DocumentTypeInfo,
}

impl TypeRecorder {
    /// Seeds a recorder with every formulation in `groups`, located by row,
    /// without re-running `ProtoParser`. Formulations are parsed lazily on
    /// first claim as either an expression or a declaration.
    #[allow(dead_code)]
    pub(super) fn from_proto_groups(groups: &[ProtoGroup]) -> Self {
        let targets = collect_targets_from_groups(groups);
        let len = targets.len();
        Self {
            targets,
            item_start: 0,
            item_end: len,
            info: DocumentTypeInfo::new(),
        }
    }

    /// Seeds a recorder for a single top-level proto group (used by item-level
    /// parallel checking so each worker handles only one item's targets).
    pub(super) fn from_proto_group(group: &ProtoGroup) -> Self {
        let mut targets = Vec::new();
        collect_group_targets(group, &mut targets);
        targets.sort_by_key(|target| target.row);
        let len = targets.len();
        Self {
            targets,
            item_start: 0,
            item_end: len,
            info: DocumentTypeInfo::new(),
        }
    }

    /// Restricts matching to the rows of the top-level item about to be walked.
    pub(super) fn begin_item(&mut self, rows: Range<usize>) {
        self.item_start = self.targets.partition_point(|target| target.row < rows.start);
        self.item_end = self.targets.partition_point(|target| target.row < rows.end);
    }

    pub(super) fn claim_expression(&mut self, expression: &Expression) -> Option<Claim> {
        let slice = &mut self.targets[self.item_start..self.item_end];
        let target = slice.iter_mut().find(|target| {
            !target.matched
                && target
                    .parsed_expression()
                    .is_some_and(|parsed| parsed == expression)
        })?;
        target.matched = true;
        let claim = Claim {
            row: target.row,
            text: target.text.clone(),
        };
        while self.item_start < self.item_end && self.targets[self.item_start].matched {
            self.item_start += 1;
        }
        Some(claim)
    }

    pub(super) fn claim_declaration(&mut self, statement: &DeclarationStatement) -> Option<Claim> {
        let slice = &mut self.targets[self.item_start..self.item_end];
        let target = slice.iter_mut().find(|target| {
            !target.matched
                && target
                    .parsed_declaration()
                    .is_some_and(|parsed| parsed == statement)
        })?;
        target.matched = true;
        let claim = Claim {
            row: target.row,
            text: target.text.clone(),
        };
        while self.item_start < self.item_end && self.targets[self.item_start].matched {
            self.item_start += 1;
        }
        Some(claim)
    }

    pub(super) fn record(&mut self, claim: Claim, entries: Vec<TypeEntry>) {
        if entries.is_empty() {
            return;
        }
        self.info.insert(claim.row, entries);
    }

    pub(super) fn finish(self) -> DocumentTypeInfo {
        self.info
    }
}

/// Renders a fact as a predicate about its (implied) subject — `is \real`
/// rather than `x is \real` — because the entry it annotates already names the
/// expression the fact is about.
pub(super) fn format_fact_predicate(fact: &TypeFact) -> String {
    match fact {
        TypeFact::Is { ty, .. } | TypeFact::RefinedIs { ty, .. } => format!("is {ty}"),
        TypeFact::Spec {
            operator, target, ..
        } => format!("\"{operator}\" {target}"),
        TypeFact::InfixSpec {
            signature,
            args,
            target,
            ..
        } => {
            let rendered_args = if args.is_empty() {
                String::new()
            } else {
                format!("{{{}}}", args.join(", "))
            };
            format!("{signature}{rendered_args} {target}")
        }
        TypeFact::MemberOf { collection, .. } => format!("in {collection}"),
        TypeFact::FunctionType { inputs, output, .. } => format!(
            "is ({}) => ({})",
            inputs
                .iter()
                .map(format_spec_predicate)
                .collect::<Vec<_>>()
                .join(", "),
            format_spec_predicate(output)
        ),
    }
}

// =============================================================================

/// A line the recorder is looking for, with lazy formulation parsing so each
/// target is parsed only as the form (`Expression` or `DeclarationStatement`)
/// actually queried for it.
struct Target {
    row: usize,
    /// The formulation exactly as written, used as the outermost entry's label
    /// so the popup echoes the author's own spelling rather than a normalized
    /// rendering of it.
    text: String,
    declaration: OnceCell<Option<Box<DeclarationStatement>>>,
    expression: OnceCell<Option<Box<Expression>>>,
    matched: bool,
}

impl Target {
    fn parsed_declaration(&self) -> Option<&DeclarationStatement> {
        self.declaration
            .get_or_init(|| {
                parse_refined_declaration_statement(&self.text)
                    .ok()
                    .map(Box::new)
            })
            .as_deref()
    }

    fn parsed_expression(&self) -> Option<&Expression> {
        self.expression
            .get_or_init(|| parse_expression(&self.text).ok().map(Box::new))
            .as_deref()
    }
}

/// Every candidate formulation line in `groups`, tagged with its row.
///
/// Parse failures are dropped silently during lazy parsing: a formulation the
/// checker cannot read is already being reported as a diagnostic, and a line
/// with no target simply has no type information.
fn collect_targets_from_groups(groups: &[ProtoGroup]) -> Vec<Target> {
    let mut targets = Vec::new();
    for group in groups {
        collect_group_targets(group, &mut targets);
    }
    targets.sort_by_key(|target| target.row);
    targets
}

fn collect_group_targets(group: &ProtoGroup, targets: &mut Vec<Target>) {
    for section in &group.sections {
        if matches!(
            section.label.as_str(),
            "Id" | "Title"
                | "SectionTitle"
                | "SubsectionTitle"
                | "Text"
                | "Metadata"
                | "References"
                | "Documented"
                | "Proof"
        ) {
            continue;
        }
        if let Some(inline) = section.inline_argument.as_deref() {
            push_target(section.metadata.row, inline, targets);
        }
        for argument in &section.arguments {
            match argument {
                ProtoArgument::Formulation(formulation) => {
                    push_target(formulation.metadata.row, &formulation.text, targets);
                }
                ProtoArgument::Group(nested) => collect_group_targets(nested, targets),
                ProtoArgument::Text(_) => {}
            }
        }
    }
}

fn push_target(row: usize, text: &str, targets: &mut Vec<Target>) {
    let text = text.trim();
    if text.is_empty() || text.starts_with('"') {
        return;
    }

    targets.push(Target {
        row,
        text: text.to_owned(),
        declaration: OnceCell::new(),
        expression: OnceCell::new(),
        matched: false,
    });
}

fn format_spec_predicate(spec: &FunctionTypeFactSpec) -> String {
    match spec {
        FunctionTypeFactSpec::Is { ty, .. } => format!("_ is {ty}"),
        FunctionTypeFactSpec::Spec { operator, target } => format!("_ \"{operator}\" {target}"),
    }
}
