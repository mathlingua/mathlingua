use std::collections::HashMap;
use std::path::{Path, PathBuf};
use crate::events::{EventLocation, EventLog, EventPosition, EventSpan, Level};
use crate::frontend::*;
mod check;
mod definition;
mod euf;
mod facts;
mod justify;
mod locator;
mod properties;
mod rename;
mod shapes;
mod typecheck;
mod typeinfo;
mod types;
mod uses;
mod validation;
mod walk;
pub use check::{
    check_documents, check_documents_collecting_all_type_info,
    check_documents_collecting_all_type_info_with_options, check_documents_collecting_type_info,
    check_documents_collecting_type_info_filtered,
    check_documents_collecting_type_info_with_options,
};
pub use definition::{DefinitionSite, find_definition};
pub use rename::{
    RenameEditPlan, RenameError, RenamePreparation, RenameSpan, plan_rename, prepare_rename,
};
pub use typeinfo::{CollectionTypeInfo, DocumentTypeInfo, TypeEntry};
pub(crate) use justify::{ProofTreePlan, format_proof_tree_entry, run_justify_search};
pub(crate) use uses::{collect_definition_locations, command_occurrences};
use euf::*;
use facts::*;
use justify::*;
use locator::*;
use properties::*;
use shapes::*;
use typecheck::*;
use typeinfo::*;
use types::*;
use validation::*;
use walk::*;

/// Specialized mapping-parameter signature data needed by the view registry.
/// Keeping the semantic pattern types private prevents the renderer from
/// acquiring a second, subtly different interpretation of header syntax.
pub(crate) fn mapping_parameter_header_signatures(
    header: &CommandHeader,
) -> Option<(String, String)> {
    placeholder_signature_for_header(header)
        .ok()
        .flatten()
        .map(|(signature, pattern)| (signature, pattern.general_signature))
}

/// Concrete and general signatures plus actual mapping-slot information for a
/// command invocation that uses mapping parameters.
pub(crate) fn mapping_parameter_invocation_signatures(
    command: &CommandExpression,
) -> Option<(String, String, usize, Vec<usize>)> {
    placeholder_invocation_for_command_expression(command).map(|invocation| {
        (
            invocation.signature,
            invocation.general_signature,
            invocation.mapping_arity,
            invocation.selected_positions,
        )
    })
}

/// Substitutes bare parameter names in an expression AST with replacement
/// expressions, respecting local binders inside `Mapping` and `Set`.
pub(crate) fn substitute_expression_ast(
    expression: &Expression,
    substitutions: &HashMap<String, Expression>,
) -> Expression {
    typecheck::substitute_expression(expression, substitutions)
}

// =============================================================================

const ORIGIN: &str = "semantic_check";
