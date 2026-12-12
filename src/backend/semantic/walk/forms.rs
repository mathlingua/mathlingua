use super::*;

pub(in crate::backend::semantic) fn walk_form_or_declaration(
    form: &FormOrDeclaration,
    visit: &mut impl FnMut(&SignatureShape),
) {
    match &form.kind {
        FormOrDeclarationKind::Name(_) | FormOrDeclarationKind::MappingParameter { .. } => {}
        FormOrDeclarationKind::FunctionDeclaration { .. } => {}
        FormOrDeclarationKind::TupleDeclaration { form, .. } => walk_tuple_form(form, visit),
        FormOrDeclarationKind::SetDeclaration { form, .. } => {
            walk_set_target(&form.target, visit);
        }
        FormOrDeclarationKind::InfixOperator { .. }
        | FormOrDeclarationKind::PrefixOperator { .. }
        | FormOrDeclarationKind::PostfixOperator { .. } => {}
    }
}

pub(in crate::backend::semantic) fn walk_tuple_form(
    form: &TupleForm,
    visit: &mut impl FnMut(&SignatureShape),
) {
    for element in &form.elements {
        if let TupleFormElement::Form(form) = element {
            walk_form_or_declaration(form, visit);
        }
    }
}

pub(in crate::backend::semantic) fn walk_placeholder_form(
    form: &PlaceholderForm,
    _visit: &mut impl FnMut(&SignatureShape),
) {
    match &form.kind {
        PlaceholderFormKind::Placeholder(_) | PlaceholderFormKind::Variadic(_) => {}
        PlaceholderFormKind::Function { .. } => {}
    }
}

// =============================================================================

fn walk_set_target(target: &SetTarget, visit: &mut impl FnMut(&SignatureShape)) {
    match &target.kind {
        SetTargetKind::Name(_) | SetTargetKind::PlaceholderForm(_) => {}
        SetTargetKind::Expression { expression, .. } => {
            super::expressions::walk_expression(expression, visit)
        }
        SetTargetKind::Alias { target, .. } | SetTargetKind::Introduction { target, .. } => {
            walk_set_target(target, visit)
        }
        SetTargetKind::Function { arguments, .. } => {
            for argument in arguments {
                walk_set_target(argument, visit);
            }
        }
        SetTargetKind::Tuple(elements) => {
            for element in elements {
                if let SetTargetElement::Target(target) = element {
                    walk_set_target(target, visit);
                }
            }
        }
    }
}
