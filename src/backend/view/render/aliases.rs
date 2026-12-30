use super::*;

pub(super) enum LocalTypeAliasRender {
    Written(String),
    Expanded(Expression, RenderRegistry),
}

pub(super) fn render_local_name_alias(name: &str, registry: &RenderRegistry) -> Option<String> {
    if registry.local_aliases.is_empty() {
        return None;
    }
    let target = unstropped_alias_name(name);
    for (index, local) in registry.local_aliases.iter().enumerate() {
        if registry.active_local_aliases.contains(&index) {
            continue;
        }
        let ExpressionAliasLhs::Form(FormOrDeclaration {
            kind: FormOrDeclarationKind::Name(lhs_name),
            ..
        }) = &local.alias.lhs
        else {
            continue;
        };
        if unstropped_alias_name(lhs_name) == target {
            if let Some(written) = local.written.as_deref() {
                let mut substitutions = HashMap::new();
                insert_parameter_substitution(
                    &mut substitutions,
                    lhs_name,
                    escape_math_identifier(name, registry),
                );
                return Some(substitute_math_template(written, &substitutions));
            }
            let next_registry = registry.with_active_local_alias(index);
            return Some(render_expression(&local.alias.expression, &next_registry));
        }
    }
    None
}

pub(super) fn render_local_function_alias(
    name: &str,
    arguments: &[Expression],
    registry: &RenderRegistry,
) -> Option<String> {
    if registry.local_aliases.is_empty() {
        return None;
    }
    let target = unstropped_alias_name(name);
    for (index, local) in registry.local_aliases.iter().enumerate() {
        if registry.active_local_aliases.contains(&index) {
            continue;
        }
        let ExpressionAliasLhs::Form(form) = &local.alias.lhs else {
            continue;
        };
        match &form.kind {
            FormOrDeclarationKind::FunctionDeclaration {
                name: alias_opt_name,
                form,
            } => {
                let fn_name = alias_opt_name.as_ref().unwrap_or(&form.name);
                if unstropped_alias_name(fn_name) != target
                    || form.magnetic_placeholder.is_some()
                    || form.variadic_parameter.is_some()
                {
                    continue;
                }
                if form.placeholders.len() != arguments.len() {
                    continue;
                }
                if let Some(written) = local.written.as_deref() {
                    let mut substitutions = HashMap::new();
                    insert_parameter_substitution(
                        &mut substitutions,
                        fn_name,
                        escape_math_identifier(name, registry),
                    );
                    for (param, arg) in form.placeholders.iter().zip(arguments) {
                        insert_parameter_substitution(
                            &mut substitutions,
                            &param.name,
                            render_expression(arg, registry),
                        );
                    }
                    return Some(substitute_math_template(written, &substitutions));
                }
                let mut substitutions = HashMap::new();
                for (param, arg) in form.placeholders.iter().zip(arguments) {
                    substitutions.insert(
                        param.name.clone(),
                        expand_local_aliases_for_render(arg, registry),
                    );
                }
                let expanded = crate::backend::semantic::substitute_expression_ast(
                    &local.alias.expression,
                    &substitutions,
                );
                let next_registry = registry.with_active_local_alias(index);
                return Some(render_expression(&expanded, &next_registry));
            }
            FormOrDeclarationKind::Name(lhs_name) if unstropped_alias_name(lhs_name) == target => {
                if let Some(written) = local.written.as_deref() {
                    let mut substitutions = HashMap::new();
                    insert_parameter_substitution(
                        &mut substitutions,
                        lhs_name,
                        escape_math_identifier(name, registry),
                    );
                    let callee = substitute_math_template(written, &substitutions);
                    let args = arguments
                        .iter()
                        .map(|argument| render_expression(argument, registry))
                        .collect::<Vec<_>>()
                        .join(", ");
                    return Some(format!("{callee}({args})"));
                }
                let expanded_args = arguments
                    .iter()
                    .map(|arg| expand_local_aliases_for_render(arg, registry))
                    .collect::<Vec<_>>();
                let next_registry = registry.with_active_local_alias(index);
                let expanded_target =
                    expand_local_aliases_for_render(&local.alias.expression, &next_registry);
                match expanded_target.kind {
                    ExpressionKind::MemberAccess {
                        owner,
                        name: member,
                    } => {
                        let call = Expression::new(
                            expanded_target.span,
                            ExpressionKind::MemberCall {
                                owner,
                                name: member,
                                arguments: expanded_args,
                            },
                        );
                        return Some(render_expression(&call, &next_registry));
                    }
                    ExpressionKind::Name(target_name) => {
                        let call = Expression::new(
                            expanded_target.span,
                            ExpressionKind::FunctionCall {
                                name: target_name,
                                arguments: expanded_args,
                            },
                        );
                        return Some(render_expression(&call, &next_registry));
                    }
                    _ => {
                        let callee = render_expression(&expanded_target, &next_registry);
                        let args = expanded_args
                            .iter()
                            .map(|argument| render_expression(argument, &next_registry))
                            .collect::<Vec<_>>()
                            .join(", ");
                        return Some(format!("{callee}({args})"));
                    }
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn render_local_member_alias(
    owner: &Expression,
    name: &str,
    arguments: &[Expression],
    registry: &RenderRegistry,
) -> Option<String> {
    if registry.local_aliases.is_empty() {
        return None;
    }
    for (index, local) in registry.local_aliases.iter().enumerate() {
        if registry.active_local_aliases.contains(&index) {
            continue;
        }
        let ExpressionAliasLhs::Member(member) = &local.alias.lhs else {
            continue;
        };
        if member.member != name || member.arguments.len() != arguments.len() {
            continue;
        }
        if let Some(written) = local.written.as_deref() {
            let mut substitutions = HashMap::new();
            insert_parameter_substitution(
                &mut substitutions,
                &member.owner,
                render_expression(owner, registry),
            );
            for (param, arg) in member.arguments.iter().zip(arguments) {
                insert_parameter_substitution(
                    &mut substitutions,
                    &param.name,
                    render_expression(arg, registry),
                );
            }
            return Some(substitute_math_template(written, &substitutions));
        }
        let mut substitutions = HashMap::new();
        substitutions.insert(
            member.owner.clone(),
            expand_local_aliases_for_render(owner, registry),
        );
        for (param, arg) in member.arguments.iter().zip(arguments) {
            substitutions.insert(
                param.name.clone(),
                expand_local_aliases_for_render(arg, registry),
            );
        }
        let expanded = crate::backend::semantic::substitute_expression_ast(
            &local.alias.expression,
            &substitutions,
        );
        let next_registry = registry.with_active_local_alias(index);
        return Some(render_expression(&expanded, &next_registry));
    }
    None
}

pub(super) fn render_local_binary_alias(
    left: &Expression,
    operator: &BinaryOperator,
    right: &Expression,
    registry: &RenderRegistry,
) -> Option<String> {
    if registry.local_aliases.is_empty() {
        return None;
    }
    let (symbol, kind) = binary_operator_symbol_and_kind(operator);
    for (index, local) in registry.local_aliases.iter().enumerate() {
        if registry.active_local_aliases.contains(&index) {
            continue;
        }
        let ExpressionAliasLhs::Form(FormOrDeclaration {
            kind:
                FormOrDeclarationKind::InfixOperator {
                    left: left_param,
                    operator: alias_op,
                    right: right_param,
                },
            ..
        }) = &local.alias.lhs
        else {
            continue;
        };
        if alias_op.text == symbol && alias_op.kind == kind {
            if let Some(written) = local.written.as_deref() {
                let mut substitutions = HashMap::new();
                insert_parameter_substitution(
                    &mut substitutions,
                    &left_param.name,
                    render_expression(left, registry),
                );
                insert_parameter_substitution(
                    &mut substitutions,
                    &right_param.name,
                    render_expression(right, registry),
                );
                return Some(substitute_math_template(written, &substitutions));
            }
            let mut substitutions = HashMap::new();
            substitutions.insert(
                left_param.name.clone(),
                expand_local_aliases_for_render(left, registry),
            );
            substitutions.insert(
                right_param.name.clone(),
                expand_local_aliases_for_render(right, registry),
            );
            let expanded = crate::backend::semantic::substitute_expression_ast(
                &local.alias.expression,
                &substitutions,
            );
            let next_registry = registry.with_active_local_alias(index);
            return Some(render_expression(&expanded, &next_registry));
        }
    }
    None
}

pub(super) fn render_local_prefix_alias(
    operator: &UnaryOperator,
    expression: &Expression,
    registry: &RenderRegistry,
) -> Option<String> {
    if registry.local_aliases.is_empty() {
        return None;
    }
    let symbol = unary_operator_symbol(operator);
    for (index, local) in registry.local_aliases.iter().enumerate() {
        if registry.active_local_aliases.contains(&index) {
            continue;
        }
        let ExpressionAliasLhs::Form(FormOrDeclaration {
            kind:
                FormOrDeclarationKind::PrefixOperator {
                    operator: alias_op,
                    placeholder,
                },
            ..
        }) = &local.alias.lhs
        else {
            continue;
        };
        if alias_op.text == symbol {
            if let Some(written) = local.written.as_deref() {
                let mut substitutions = HashMap::new();
                insert_parameter_substitution(
                    &mut substitutions,
                    &placeholder.name,
                    render_expression(expression, registry),
                );
                return Some(substitute_math_template(written, &substitutions));
            }
            let mut substitutions = HashMap::new();
            substitutions.insert(
                placeholder.name.clone(),
                expand_local_aliases_for_render(expression, registry),
            );
            let expanded = crate::backend::semantic::substitute_expression_ast(
                &local.alias.expression,
                &substitutions,
            );
            let next_registry = registry.with_active_local_alias(index);
            return Some(render_expression(&expanded, &next_registry));
        }
    }
    None
}

pub(super) fn render_local_postfix_alias(
    expression: &Expression,
    operator: &Operator,
    registry: &RenderRegistry,
) -> Option<String> {
    if registry.local_aliases.is_empty() {
        return None;
    }
    for (index, local) in registry.local_aliases.iter().enumerate() {
        if registry.active_local_aliases.contains(&index) {
            continue;
        }
        let ExpressionAliasLhs::Form(FormOrDeclaration {
            kind:
                FormOrDeclarationKind::PostfixOperator {
                    placeholder,
                    operator: alias_op,
                },
            ..
        }) = &local.alias.lhs
        else {
            continue;
        };
        if alias_op.text == operator.text {
            if let Some(written) = local.written.as_deref() {
                let mut substitutions = HashMap::new();
                insert_parameter_substitution(
                    &mut substitutions,
                    &placeholder.name,
                    render_expression(expression, registry),
                );
                return Some(substitute_math_template(written, &substitutions));
            }
            let mut substitutions = HashMap::new();
            substitutions.insert(
                placeholder.name.clone(),
                expand_local_aliases_for_render(expression, registry),
            );
            let expanded = crate::backend::semantic::substitute_expression_ast(
                &local.alias.expression,
                &substitutions,
            );
            let next_registry = registry.with_active_local_alias(index);
            return Some(render_expression(&expanded, &next_registry));
        }
    }
    None
}

pub(super) fn render_local_command_alias(
    command: &CommandExpression,
    registry: &RenderRegistry,
) -> Option<String> {
    match resolve_local_command_alias_for_type(command, registry)? {
        LocalTypeAliasRender::Written(latex) => Some(append_command_context_suffix(
            latex,
            command.context.as_ref(),
            registry,
        )),
        LocalTypeAliasRender::Expanded(expanded, next_registry) => {
            let latex = render_expression(&expanded, &next_registry);
            Some(append_command_context_suffix(
                latex,
                command.context.as_ref(),
                registry,
            ))
        }
    }
}

pub(super) fn resolve_local_command_alias_for_type(
    command: &CommandExpression,
    registry: &RenderRegistry,
) -> Option<LocalTypeAliasRender> {
    if registry.local_aliases.is_empty() {
        return None;
    }
    for (index, local) in registry.local_aliases.iter().enumerate() {
        if registry.active_local_aliases.contains(&index) {
            continue;
        }
        let ExpressionAliasLhs::Command(header) = &local.alias.lhs else {
            continue;
        };
        let Some((params, actuals)) = match_command_alias(header, command) else {
            continue;
        };
        if let Some(written) = local.written.as_deref() {
            let mut substitutions = HashMap::new();
            for (param, actual) in params.iter().zip(&actuals) {
                insert_parameter_substitution(
                    &mut substitutions,
                    param,
                    render_expression(actual, registry),
                );
            }
            if let Some(context) = &command.context {
                for argument in &context.arguments {
                    if let CommandContextArgument::Assignment { name, value, .. } = argument {
                        insert_parameter_substitution(
                            &mut substitutions,
                            name,
                            render_expression(value, registry),
                        );
                    }
                }
            }
            return Some(LocalTypeAliasRender::Written(substitute_math_template(
                written,
                &substitutions,
            )));
        }

        let mut substitutions = HashMap::new();
        for (param, actual) in params.iter().zip(&actuals) {
            substitutions.insert(
                param.clone(),
                expand_local_aliases_for_render(actual, registry),
            );
        }
        let expanded = crate::backend::semantic::substitute_expression_ast(
            &local.alias.expression,
            &substitutions,
        );
        return Some(LocalTypeAliasRender::Expanded(
            expanded,
            registry.with_active_local_alias(index),
        ));
    }
    None
}

pub(super) fn render_local_infix_command_alias(
    left: &Expression,
    command: &InfixCommand,
    right: &Expression,
    registry: &RenderRegistry,
) -> Option<String> {
    if registry.local_aliases.is_empty() {
        return None;
    }
    for (index, local) in registry.local_aliases.iter().enumerate() {
        if registry.active_local_aliases.contains(&index) {
            continue;
        }
        let ExpressionAliasLhs::InfixCommand(header) = &local.alias.lhs else {
            continue;
        };
        let Some((params, actuals)) = match_infix_command_alias(header, left, command, right)
        else {
            continue;
        };
        if let Some(written) = local.written.as_deref() {
            let mut substitutions = HashMap::new();
            for (param, actual) in params.iter().zip(&actuals) {
                insert_parameter_substitution(
                    &mut substitutions,
                    param,
                    render_expression(actual, registry),
                );
            }
            return Some(substitute_math_template(written, &substitutions));
        }

        let mut substitutions = HashMap::new();
        for (param, actual) in params.iter().zip(&actuals) {
            substitutions.insert(
                param.clone(),
                expand_local_aliases_for_render(actual, registry),
            );
        }
        let expanded = crate::backend::semantic::substitute_expression_ast(
            &local.alias.expression,
            &substitutions,
        );
        let next_registry = registry.with_active_local_alias(index);
        return Some(render_expression(&expanded, &next_registry));
    }
    None
}

// =============================================================================

fn unstropped_alias_name(name: &str) -> &str {
    name.strip_prefix('`')
        .and_then(|inner| inner.strip_suffix('`'))
        .unwrap_or(name)
}

fn binary_operator_symbol_and_kind(operator: &BinaryOperator) -> (&str, NamedOperatorKind) {
    match operator {
        BinaryOperator::Equality(operator)
        | BinaryOperator::Special(operator)
        | BinaryOperator::Add(operator)
        | BinaryOperator::Subtract(operator)
        | BinaryOperator::Multiply(operator)
        | BinaryOperator::Divide(operator)
        | BinaryOperator::Power(operator) => (&operator.text, operator.kind),
        BinaryOperator::Named(operator) => (&operator.name, operator.kind),
    }
}

fn unary_operator_symbol(operator: &UnaryOperator) -> &str {
    match operator {
        UnaryOperator::Arithmetic(operator) | UnaryOperator::Named(operator) => &operator.text,
    }
}

fn simple_alias_param_name(form: &FormOrDeclaration) -> Option<String> {
    match &form.kind {
        FormOrDeclarationKind::Name(name) => Some(name.clone()),
        _ => None,
    }
}

fn match_curly_arg_groups(
    header_groups: &[CurlyHeadingArgs],
    expr_groups: &[CurlyExpressionArgs],
    params: &mut Vec<String>,
    actuals: &mut Vec<Expression>,
) -> bool {
    if header_groups.len() != expr_groups.len() {
        return false;
    }
    for (h_group, e_group) in header_groups.iter().zip(expr_groups) {
        if h_group.variadic.is_some() || h_group.forms.len() != e_group.expressions.len() {
            return false;
        }
        for (form, expr) in h_group.forms.iter().zip(&e_group.expressions) {
            let Some(name) = simple_alias_param_name(form) else {
                return false;
            };
            params.push(name);
            actuals.push(expr.clone());
        }
    }
    true
}

fn match_tail_parts(
    header_tail: &[CommandHeaderTailPart],
    expr_tail: &[CommandExpressionTailPart],
    params: &mut Vec<String>,
    actuals: &mut Vec<Expression>,
) -> bool {
    let mut expr_index = 0usize;
    for h_part in header_tail {
        let h_label = format_chain(&h_part.chain);
        if let Some(e_part) = expr_tail.get(expr_index)
            && format_chain(&e_part.chain) == h_label
        {
            if !match_curly_arg_groups(&h_part.args, &e_part.args, params, actuals) {
                return false;
            }
            expr_index += 1;
        } else if !h_part.optional {
            return false;
        }
    }
    expr_index == expr_tail.len()
}

fn match_command_alias(
    header: &CommandHeaderNode,
    command: &CommandExpression,
) -> Option<(Vec<String>, Vec<Expression>)> {
    if format_chain(&header.chain) != format_chain(&command.chain) {
        return None;
    }
    let mut params = Vec::new();
    let mut actuals = Vec::new();
    if !match_curly_arg_groups(&header.head_args, &command.head_args, &mut params, &mut actuals) {
        return None;
    }
    if !match_tail_parts(&header.tail, &command.tail, &mut params, &mut actuals) {
        return None;
    }
    if header.paren_args.len() != command.paren_args.len() {
        return None;
    }
    for (h_group, e_group) in header.paren_args.iter().zip(&command.paren_args) {
        if h_group.forms.len() != e_group.expressions.len() {
            return None;
        }
        for (form, expr) in h_group.forms.iter().zip(&e_group.expressions) {
            params.push(simple_alias_param_name(form)?);
            actuals.push(expr.clone());
        }
    }
    Some((params, actuals))
}

fn match_infix_command_alias(
    header: &InfixCommandHeader,
    left: &Expression,
    command: &InfixCommand,
    right: &Expression,
) -> Option<(Vec<String>, Vec<Expression>)> {
    if format_chain(&header.chain) != format_chain(&command.chain) {
        return None;
    }
    let mut params = Vec::new();
    let mut actuals = Vec::new();
    if let Some(left_form) = &header.left {
        params.push(simple_alias_param_name(left_form)?);
        actuals.push(left.clone());
    }
    if !match_curly_arg_groups(&header.head_args, &command.head_args, &mut params, &mut actuals) {
        return None;
    }
    if !match_tail_parts(&header.tail, &command.tail, &mut params, &mut actuals) {
        return None;
    }
    if let Some(right_form) = &header.right {
        params.push(simple_alias_param_name(right_form)?);
        actuals.push(right.clone());
    }
    Some((params, actuals))
}

fn has_expandable_local_aliases(registry: &RenderRegistry) -> bool {
    registry
        .local_aliases
        .iter()
        .enumerate()
        .any(|(idx, local)| !registry.active_local_aliases.contains(&idx) && local.written.is_none())
}

/// Bottom-up expansion of local expression aliases that have no explicit
/// `written:` override, so nested uses of the same alias (e.g. `(A - B) - C`,
/// `f(f(x))`, or `(A \.cup./ B) \.cup./ C`) expand before the outer alias marks
/// itself active.
fn expand_local_aliases_for_render(
    expression: &Expression,
    registry: &RenderRegistry,
) -> Expression {
    if !has_expandable_local_aliases(registry) {
        return expression.clone();
    }
    let mut active = registry.active_local_aliases.clone();
    expand_aliases_inner(expression, &registry.local_aliases, &mut active)
}

fn expand_aliases_inner(
    expression: &Expression,
    aliases: &[LocalAliasRender],
    active: &mut Vec<usize>,
) -> Expression {
    match &expression.kind {
        ExpressionKind::Name(name) => {
            let target = unstropped_alias_name(name);
            for (index, local) in aliases.iter().enumerate() {
                if active.contains(&index) || local.written.is_some() {
                    continue;
                }
                let ExpressionAliasLhs::Form(FormOrDeclaration {
                    kind: FormOrDeclarationKind::Name(lhs_name),
                    ..
                }) = &local.alias.lhs
                else {
                    continue;
                };
                if unstropped_alias_name(lhs_name) == target {
                    active.push(index);
                    let result = expand_aliases_inner(&local.alias.expression, aliases, active);
                    active.pop();
                    return result;
                }
            }
            expression.clone()
        }
        ExpressionKind::FunctionCall { name, arguments } => {
            let expanded_args = arguments
                .iter()
                .map(|arg| expand_aliases_inner(arg, aliases, active))
                .collect::<Vec<_>>();
            let target = unstropped_alias_name(name);
            for (index, local) in aliases.iter().enumerate() {
                if active.contains(&index) || local.written.is_some() {
                    continue;
                }
                let ExpressionAliasLhs::Form(form) = &local.alias.lhs else {
                    continue;
                };
                match &form.kind {
                    FormOrDeclarationKind::FunctionDeclaration {
                        name: alias_opt_name,
                        form,
                    } => {
                        let fn_name = alias_opt_name.as_ref().unwrap_or(&form.name);
                        if unstropped_alias_name(fn_name) != target
                            || form.magnetic_placeholder.is_some()
                            || form.variadic_parameter.is_some()
                            || form.placeholders.len() != expanded_args.len()
                        {
                            continue;
                        }
                        let substitutions = form
                            .placeholders
                            .iter()
                            .map(|p| p.name.clone())
                            .zip(expanded_args)
                            .collect::<HashMap<_, _>>();
                        let substituted = crate::backend::semantic::substitute_expression_ast(
                            &local.alias.expression,
                            &substitutions,
                        );
                        active.push(index);
                        let result = expand_aliases_inner(&substituted, aliases, active);
                        active.pop();
                        return result;
                    }
                    FormOrDeclarationKind::Name(lhs_name)
                        if unstropped_alias_name(lhs_name) == target =>
                    {
                        active.push(index);
                        let rhs = expand_aliases_inner(&local.alias.expression, aliases, active);
                        active.pop();
                        match rhs.kind {
                            ExpressionKind::MemberAccess {
                                owner,
                                name: member,
                            } => {
                                return Expression::new(
                                    expression.span,
                                    ExpressionKind::MemberCall {
                                        owner,
                                        name: member,
                                        arguments: expanded_args,
                                    },
                                );
                            }
                            ExpressionKind::Name(target_name) => {
                                return Expression::new(
                                    expression.span,
                                    ExpressionKind::FunctionCall {
                                        name: target_name,
                                        arguments: expanded_args,
                                    },
                                );
                            }
                            _ => {}
                        }
                        break;
                    }
                    _ => {}
                }
            }
            Expression::new(
                expression.span,
                ExpressionKind::FunctionCall {
                    name: name.clone(),
                    arguments: expanded_args,
                },
            )
        }
        ExpressionKind::MemberCall {
            owner,
            name,
            arguments,
        } => {
            let expanded_owner = expand_aliases_inner(owner, aliases, active);
            let expanded_args = arguments
                .iter()
                .map(|arg| expand_aliases_inner(arg, aliases, active))
                .collect::<Vec<_>>();
            if !matches!(expanded_owner.kind, ExpressionKind::Command(_)) {
                for (index, local) in aliases.iter().enumerate() {
                    if active.contains(&index) || local.written.is_some() {
                        continue;
                    }
                    let ExpressionAliasLhs::Member(member) = &local.alias.lhs else {
                        continue;
                    };
                    if member.member != *name || member.arguments.len() != expanded_args.len() {
                        continue;
                    }
                    let mut substitutions = HashMap::new();
                    substitutions.insert(member.owner.clone(), expanded_owner);
                    for (param, arg) in member.arguments.iter().zip(expanded_args) {
                        substitutions.insert(param.name.clone(), arg);
                    }
                    let substituted = crate::backend::semantic::substitute_expression_ast(
                        &local.alias.expression,
                        &substitutions,
                    );
                    active.push(index);
                    let result = expand_aliases_inner(&substituted, aliases, active);
                    active.pop();
                    return result;
                }
            }
            Expression::new(
                expression.span,
                ExpressionKind::MemberCall {
                    owner: Box::new(expanded_owner),
                    name: name.clone(),
                    arguments: expanded_args,
                },
            )
        }
        ExpressionKind::MemberAccess { owner, name } => {
            let expanded_owner = expand_aliases_inner(owner, aliases, active);
            if !matches!(expanded_owner.kind, ExpressionKind::Command(_)) {
                for (index, local) in aliases.iter().enumerate() {
                    if active.contains(&index) || local.written.is_some() {
                        continue;
                    }
                    let ExpressionAliasLhs::Member(member) = &local.alias.lhs else {
                        continue;
                    };
                    if member.member != *name || !member.arguments.is_empty() {
                        continue;
                    }
                    let mut substitutions = HashMap::new();
                    substitutions.insert(member.owner.clone(), expanded_owner);
                    let substituted = crate::backend::semantic::substitute_expression_ast(
                        &local.alias.expression,
                        &substitutions,
                    );
                    active.push(index);
                    let result = expand_aliases_inner(&substituted, aliases, active);
                    active.pop();
                    return result;
                }
            }
            Expression::new(
                expression.span,
                ExpressionKind::MemberAccess {
                    owner: Box::new(expanded_owner),
                    name: name.clone(),
                },
            )
        }
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => {
            let expanded_left = expand_aliases_inner(left, aliases, active);
            let expanded_right = expand_aliases_inner(right, aliases, active);
            let (symbol, kind) = binary_operator_symbol_and_kind(operator);
            for (index, local) in aliases.iter().enumerate() {
                if active.contains(&index) || local.written.is_some() {
                    continue;
                }
                let ExpressionAliasLhs::Form(FormOrDeclaration {
                    kind:
                        FormOrDeclarationKind::InfixOperator {
                            left: left_param,
                            operator: alias_op,
                            right: right_param,
                        },
                    ..
                }) = &local.alias.lhs
                else {
                    continue;
                };
                if alias_op.text == symbol && alias_op.kind == kind {
                    let mut substitutions = HashMap::new();
                    substitutions.insert(left_param.name.clone(), expanded_left);
                    substitutions.insert(right_param.name.clone(), expanded_right);
                    let substituted = crate::backend::semantic::substitute_expression_ast(
                        &local.alias.expression,
                        &substitutions,
                    );
                    active.push(index);
                    let result = expand_aliases_inner(&substituted, aliases, active);
                    active.pop();
                    return result;
                }
            }
            Expression::new(
                expression.span,
                ExpressionKind::Binary {
                    left: Box::new(expanded_left),
                    operator: operator.clone(),
                    right: Box::new(expanded_right),
                },
            )
        }
        ExpressionKind::Prefix {
            operator,
            expression: inner,
        } => {
            let expanded_inner = expand_aliases_inner(inner, aliases, active);
            let symbol = unary_operator_symbol(operator);
            for (index, local) in aliases.iter().enumerate() {
                if active.contains(&index) || local.written.is_some() {
                    continue;
                }
                let ExpressionAliasLhs::Form(FormOrDeclaration {
                    kind:
                        FormOrDeclarationKind::PrefixOperator {
                            operator: alias_op,
                            placeholder,
                        },
                    ..
                }) = &local.alias.lhs
                else {
                    continue;
                };
                if alias_op.text == symbol {
                    let mut substitutions = HashMap::new();
                    substitutions.insert(placeholder.name.clone(), expanded_inner);
                    let substituted = crate::backend::semantic::substitute_expression_ast(
                        &local.alias.expression,
                        &substitutions,
                    );
                    active.push(index);
                    let result = expand_aliases_inner(&substituted, aliases, active);
                    active.pop();
                    return result;
                }
            }
            Expression::new(
                expression.span,
                ExpressionKind::Prefix {
                    operator: operator.clone(),
                    expression: Box::new(expanded_inner),
                },
            )
        }
        ExpressionKind::Postfix {
            expression: inner,
            operator,
        } => {
            let expanded_inner = expand_aliases_inner(inner, aliases, active);
            for (index, local) in aliases.iter().enumerate() {
                if active.contains(&index) || local.written.is_some() {
                    continue;
                }
                let ExpressionAliasLhs::Form(FormOrDeclaration {
                    kind:
                        FormOrDeclarationKind::PostfixOperator {
                            placeholder,
                            operator: alias_op,
                        },
                    ..
                }) = &local.alias.lhs
                else {
                    continue;
                };
                if alias_op.text == operator.text {
                    let mut substitutions = HashMap::new();
                    substitutions.insert(placeholder.name.clone(), expanded_inner);
                    let substituted = crate::backend::semantic::substitute_expression_ast(
                        &local.alias.expression,
                        &substitutions,
                    );
                    active.push(index);
                    let result = expand_aliases_inner(&substituted, aliases, active);
                    active.pop();
                    return result;
                }
            }
            Expression::new(
                expression.span,
                ExpressionKind::Postfix {
                    expression: Box::new(expanded_inner),
                    operator: operator.clone(),
                },
            )
        }
        ExpressionKind::Command(command) => {
            let expanded_cmd = expand_command_args(command, aliases, active);
            for (index, local) in aliases.iter().enumerate() {
                if active.contains(&index) || local.written.is_some() {
                    continue;
                }
                let ExpressionAliasLhs::Command(header) = &local.alias.lhs else {
                    continue;
                };
                let Some((params, actuals)) = match_command_alias(header, &expanded_cmd) else {
                    continue;
                };
                let substitutions = params.into_iter().zip(actuals).collect::<HashMap<_, _>>();
                let substituted = crate::backend::semantic::substitute_expression_ast(
                    &local.alias.expression,
                    &substitutions,
                );
                active.push(index);
                let result = expand_aliases_inner(&substituted, aliases, active);
                active.pop();
                return result;
            }
            Expression::new(expression.span, ExpressionKind::Command(expanded_cmd))
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            let expanded_left = expand_aliases_inner(left, aliases, active);
            let expanded_cmd = expand_infix_command_args(command, aliases, active);
            let expanded_right = expand_aliases_inner(right, aliases, active);
            for (index, local) in aliases.iter().enumerate() {
                if active.contains(&index) || local.written.is_some() {
                    continue;
                }
                let ExpressionAliasLhs::InfixCommand(header) = &local.alias.lhs else {
                    continue;
                };
                let Some((params, actuals)) = match_infix_command_alias(
                    header,
                    &expanded_left,
                    &expanded_cmd,
                    &expanded_right,
                ) else {
                    continue;
                };
                let substitutions = params.into_iter().zip(actuals).collect::<HashMap<_, _>>();
                let substituted = crate::backend::semantic::substitute_expression_ast(
                    &local.alias.expression,
                    &substitutions,
                );
                active.push(index);
                let result = expand_aliases_inner(&substituted, aliases, active);
                active.pop();
                return result;
            }
            Expression::new(
                expression.span,
                ExpressionKind::InfixCommand {
                    left: Box::new(expanded_left),
                    command: expanded_cmd,
                    right: Box::new(expanded_right),
                },
            )
        }
        ExpressionKind::Grouped {
            expression: inner,
            dot_delimited,
        } => Expression::new(
            expression.span,
            ExpressionKind::Grouped {
                expression: Box::new(expand_aliases_inner(inner, aliases, active)),
                dot_delimited: *dot_delimited,
            },
        ),
        ExpressionKind::Labeled {
            expression: inner,
            label,
        } => Expression::new(
            expression.span,
            ExpressionKind::Labeled {
                expression: Box::new(expand_aliases_inner(inner, aliases, active)),
                label: label.clone(),
            },
        ),
        ExpressionKind::Tuple(elements) => Expression::new(
            expression.span,
            ExpressionKind::Tuple(
                elements
                    .iter()
                    .map(|element| match element {
                        TupleExpressionElement::Expression(expr) => {
                            TupleExpressionElement::Expression(expand_aliases_inner(
                                expr, aliases, active,
                            ))
                        }
                        other => other.clone(),
                    })
                    .collect(),
            ),
        ),
        ExpressionKind::IndexedCall(call) => Expression::new(
            expression.span,
            ExpressionKind::IndexedCall(IndexedCall {
                span: call.span,
                target: call.target.clone(),
                indices: call
                    .indices
                    .iter()
                    .map(|index| expand_aliases_inner(index, aliases, active))
                    .collect(),
            }),
        ),
        ExpressionKind::Mapping { lhs, rhs } => Expression::new(
            expression.span,
            ExpressionKind::Mapping {
                lhs: Box::new(expand_aliases_inner(lhs, aliases, active)),
                rhs: Box::new(expand_aliases_inner(rhs, aliases, active)),
            },
        ),
        ExpressionKind::Set(set) => Expression::new(
            expression.span,
            ExpressionKind::Set(SetExpression {
                span: set.span,
                target: expand_set_target_aliases(&set.target, aliases, active),
                specs: set
                    .specs
                    .iter()
                    .map(|spec| expand_aliases_inner(spec, aliases, active))
                    .collect(),
                predicate: set.predicate.as_ref().map(|pred| match pred {
                    SetPredicate::Expression(expr) => SetPredicate::Expression(Box::new(
                        expand_aliases_inner(expr, aliases, active),
                    )),
                    SetPredicate::Definition { span, target, value } => SetPredicate::Definition {
                        span: *span,
                        target: expand_set_target_aliases(target, aliases, active),
                        value: Box::new(expand_aliases_inner(value, aliases, active)),
                    },
                }),
            }),
        ),
        ExpressionKind::SpecStatement(stmt) => Expression::new(
            expression.span,
            ExpressionKind::SpecStatement(SpecStatement {
                span: stmt.span,
                subject: Box::new(expand_aliases_inner(&stmt.subject, aliases, active)),
                operator: stmt.operator.clone(),
                name: stmt.name.clone(),
            }),
        ),
        ExpressionKind::SpecPredicate {
            subjects,
            operator,
            target,
        } => Expression::new(
            expression.span,
            ExpressionKind::SpecPredicate {
                subjects: subjects
                    .iter()
                    .map(|subject| expand_aliases_inner(subject, aliases, active))
                    .collect(),
                operator: operator.clone(),
                target: Box::new(expand_aliases_inner(target, aliases, active)),
            },
        ),
        ExpressionKind::SpecStatementExpr {
            subject,
            operator,
            target,
        } => Expression::new(
            expression.span,
            ExpressionKind::SpecStatementExpr {
                subject: Box::new(expand_aliases_inner(subject, aliases, active)),
                operator: operator.clone(),
                target: Box::new(expand_aliases_inner(target, aliases, active)),
            },
        ),
        ExpressionKind::InfixSpecStatement {
            subjects,
            spec,
            right,
        } => {
            let mut expanded_spec = spec.clone();
            for group in &mut expanded_spec.head_args {
                for expr in &mut group.expressions {
                    *expr = expand_aliases_inner(expr, aliases, active);
                }
            }
            for part in &mut expanded_spec.tail {
                for group in &mut part.args {
                    for expr in &mut group.expressions {
                        *expr = expand_aliases_inner(expr, aliases, active);
                    }
                }
            }
            Expression::new(
                expression.span,
                ExpressionKind::InfixSpecStatement {
                    subjects: subjects
                        .iter()
                        .map(|subject| expand_aliases_inner(subject, aliases, active))
                        .collect(),
                    spec: expanded_spec,
                    right: Box::new(expand_aliases_inner(right, aliases, active)),
                },
            )
        }
        ExpressionKind::Satisfies { subject, spec } => Expression::new(
            expression.span,
            ExpressionKind::Satisfies {
                subject: Box::new(expand_aliases_inner(subject, aliases, active)),
                spec: Box::new(expand_aliases_inner(spec, aliases, active)),
            },
        ),
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => Expression::new(
            expression.span,
            ExpressionKind::MemberOf {
                subject: Box::new(expand_aliases_inner(subject, aliases, active)),
                collection: Box::new(expand_aliases_inner(collection, aliases, active)),
            },
        ),
        ExpressionKind::FreshFor { symbol, target } => Expression::new(
            expression.span,
            ExpressionKind::FreshFor {
                symbol: Box::new(expand_aliases_inner(symbol, aliases, active)),
                target: Box::new(expand_aliases_inner(target, aliases, active)),
            },
        ),
        ExpressionKind::Coercion { ty, value } => Expression::new(
            expression.span,
            ExpressionKind::Coercion {
                ty: ty.clone(),
                value: Box::new(expand_aliases_inner(value, aliases, active)),
            },
        ),
        ExpressionKind::ViewAs {
            expression: inner,
            target,
            through,
        } => Expression::new(
            expression.span,
            ExpressionKind::ViewAs {
                expression: Box::new(expand_aliases_inner(inner, aliases, active)),
                target: target.clone(),
                through: through.as_ref().map(|cmd| {
                    let mut expanded = cmd.clone();
                    for group in &mut expanded.head_args {
                        for expr in &mut group.expressions {
                            *expr = expand_aliases_inner(expr, aliases, active);
                        }
                    }
                    for part in &mut expanded.tail {
                        for group in &mut part.args {
                            for expr in &mut group.expressions {
                                *expr = expand_aliases_inner(expr, aliases, active);
                            }
                        }
                    }
                    for group in &mut expanded.paren_args {
                        for expr in &mut group.expressions {
                            *expr = expand_aliases_inner(expr, aliases, active);
                        }
                    }
                    expanded
                }),
            },
        ),
        ExpressionKind::FunctionNamedCall { name, elements } => Expression::new(
            expression.span,
            ExpressionKind::FunctionNamedCall {
                name: name.clone(),
                elements: elements
                    .iter()
                    .map(|el| FunctionNamedExpressionElement {
                        span: el.span,
                        lhs: el.lhs.clone(),
                        expression: expand_aliases_inner(&el.expression, aliases, active),
                    })
                    .collect(),
            },
        ),
        ExpressionKind::VariadicAssignment { target, value } => Expression::new(
            expression.span,
            ExpressionKind::VariadicAssignment {
                target: target.clone(),
                value: Box::new(expand_aliases_inner(value, aliases, active)),
            },
        ),
        ExpressionKind::BuiltinCommand(command) => {
            let mut result = command.clone();
            for group in &mut result.head_args {
                for arg in &mut group.arguments {
                    if let BuiltinCommandArgument::Expression(expr) = arg {
                        *expr = expand_aliases_inner(expr, aliases, active);
                    }
                }
            }
            for part in &mut result.tail {
                for group in &mut part.args {
                    for arg in &mut group.arguments {
                        if let BuiltinCommandArgument::Expression(expr) = arg {
                            *expr = expand_aliases_inner(expr, aliases, active);
                        }
                    }
                }
            }
            Expression::new(expression.span, ExpressionKind::BuiltinCommand(result))
        }
        ExpressionKind::Operator(_)
        | ExpressionKind::InferredName(_)
        | ExpressionKind::VariadicSlice(_)
        | ExpressionKind::SubsetCall(_)
        | ExpressionKind::SpecLiteral(_)
        | ExpressionKind::IsPredicate { .. }
        | ExpressionKind::IsNotPredicate { .. }
        | ExpressionKind::IsType { .. } => expression.clone(),
    }
}

fn expand_set_target_aliases(
    target: &SetTarget,
    aliases: &[LocalAliasRender],
    active: &mut Vec<usize>,
) -> SetTarget {
    let kind = match &target.kind {
        SetTargetKind::Expression {
            expression,
            placeholders,
        } => SetTargetKind::Expression {
            expression: Box::new(expand_aliases_inner(expression, aliases, active)),
            placeholders: placeholders.clone(),
        },
        SetTargetKind::Alias { name, target } => SetTargetKind::Alias {
            name: name.clone(),
            target: Box::new(expand_set_target_aliases(target, aliases, active)),
        },
        SetTargetKind::Introduction { name, target } => SetTargetKind::Introduction {
            name: name.clone(),
            target: Box::new(expand_set_target_aliases(target, aliases, active)),
        },
        SetTargetKind::Function { name, arguments } => SetTargetKind::Function {
            name: name.clone(),
            arguments: arguments
                .iter()
                .map(|arg| expand_set_target_aliases(arg, aliases, active))
                .collect(),
        },
        SetTargetKind::Tuple(elements) => SetTargetKind::Tuple(
            elements
                .iter()
                .map(|el| match el {
                    SetTargetElement::Target(inner) => SetTargetElement::Target(
                        expand_set_target_aliases(inner, aliases, active),
                    ),
                    other => other.clone(),
                })
                .collect(),
        ),
        other => other.clone(),
    };
    SetTarget::new(target.span, kind)
}

fn expand_command_args(
    command: &CommandExpression,
    aliases: &[LocalAliasRender],
    active: &mut Vec<usize>,
) -> CommandExpression {
    let mut result = command.clone();
    for group in &mut result.head_args {
        for expr in &mut group.expressions {
            *expr = expand_aliases_inner(expr, aliases, active);
        }
    }
    for part in &mut result.tail {
        for group in &mut part.args {
            for expr in &mut group.expressions {
                *expr = expand_aliases_inner(expr, aliases, active);
            }
        }
    }
    for group in &mut result.paren_args {
        for expr in &mut group.expressions {
            *expr = expand_aliases_inner(expr, aliases, active);
        }
    }
    result
}

fn expand_infix_command_args(
    command: &InfixCommand,
    aliases: &[LocalAliasRender],
    active: &mut Vec<usize>,
) -> InfixCommand {
    let mut result = command.clone();
    for group in &mut result.head_args {
        for expr in &mut group.expressions {
            *expr = expand_aliases_inner(expr, aliases, active);
        }
    }
    for part in &mut result.tail {
        for group in &mut part.args {
            for expr in &mut group.expressions {
                *expr = expand_aliases_inner(expr, aliases, active);
            }
        }
    }
    result
}
