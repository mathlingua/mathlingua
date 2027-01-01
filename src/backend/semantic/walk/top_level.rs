use super::*;

pub(in crate::backend::semantic) fn top_level_item_aliases(
    item: &TopLevelItem,
) -> Option<&AliasesSection> {
    match item {
        TopLevelItem::Disambiguates(group) => group.aliases.as_ref(),
        TopLevelItem::Declares(group) => group.aliases.as_ref(),
        TopLevelItem::Defines(group) => group.aliases.as_ref(),
        TopLevelItem::Realizes(group) => group.aliases.as_ref(),
        TopLevelItem::Refines(group) => group.aliases.as_ref(),
        TopLevelItem::States(group) => group.aliases.as_ref(),
        TopLevelItem::Axiom(group) => group.aliases.as_ref(),
        TopLevelItem::Theorem(group) => group.aliases.as_ref(),
        TopLevelItem::Conjecture(group) => group.aliases.as_ref(),
        TopLevelItem::Example(group) => group.aliases.as_ref(),
        TopLevelItem::Relation(group) => group.aliases.as_ref(),
        TopLevelItem::Views(group) => group.aliases.as_ref(),
        TopLevelItem::Equivalent(_)
        | TopLevelItem::Specify(_)
        | TopLevelItem::Title(_)
        | TopLevelItem::SectionTitle(_)
        | TopLevelItem::SubsectionTitle(_)
        | TopLevelItem::Text(_)
        | TopLevelItem::Writing(_)
        | TopLevelItem::Person(_)
        | TopLevelItem::Resource(_)
        | TopLevelItem::Topic(_) => None,
    }
}

pub(in crate::backend::semantic) fn walk_top_level_item_body(
    item: &TopLevelItem,
    visit: &mut impl FnMut(&SignatureShape),
) {
    match item {
        TopLevelItem::Disambiguates(group) => {
            for branch in &group.branches {
                for clause in &branch.when.arguments {
                    walk_clause(clause, visit);
                }
                walk_expression(&branch.to.argument, visit);
            }
            if let Some(else_) = &group.else_ {
                walk_expression(&else_.argument, visit);
            }
            walk_optional_justification(&group.justification, visit);
        }
        TopLevelItem::Declares(group) => {
            walk_declares_target(&group.declares.argument, visit);
            if let Some(via) = &group.declares.via {
                walk_form_or_declaration(via, visit);
            }
            walk_optional_is_or_specs(&group.using, visit);
            walk_optional_clauses(&group.when, visit);
            if let Some(section) = &group.extends {
                for item in &section.arguments {
                    walk_declaration_statement(&item.statement, visit);
                    if let Some(via) = &item.via {
                        walk_form_or_declaration(via, visit);
                    }
                }
            }
            if let Some(section) = &group.specifies {
                for item in &section.arguments {
                    walk_is_or_via_item(item, visit);
                }
            }
            walk_optional_clauses(&group.satisfies, visit);
            walk_optional_requires(&group.requires, visit);
            walk_optional_enables(&group.enables, visit);
            walk_optional_justification(&group.justification, visit);
            walk_optional_properties(&group.properties, visit);
        }
        TopLevelItem::Defines(group) => {
            walk_declaration_statement(&group.defines.argument, visit);
            walk_optional_is_or_specs(&group.using, visit);
            walk_optional_clauses(&group.when, visit);
            walk_optional_specifies(&group.specifies, visit);
            if let Some(section) = &group.expresses {
                for clause in &section.arguments {
                    walk_clause(clause, visit);
                }
            }
            walk_optional_requires(&group.requires, visit);
            walk_optional_enables(&group.enables, visit);
            walk_optional_justification(&group.justification, visit);
            walk_optional_properties(&group.properties, visit);
        }
        TopLevelItem::Realizes(group) => {
            walk_declaration_statement(&group.realizes.argument, visit);
            walk_optional_is_or_specs(&group.using, visit);
            walk_optional_clauses(&group.when, visit);
            walk_optional_specifies(&group.specifies, visit);
            if let Some(section) = &group.expresses {
                for clause in &section.arguments {
                    walk_clause(clause, visit);
                }
            }
            walk_optional_requires(&group.requires, visit);
            walk_optional_enables(&group.enables, visit);
            walk_optional_justification(&group.justification, visit);
            walk_optional_properties(&group.properties, visit);
        }
        TopLevelItem::Refines(group) => {
            walk_declaration_statement(&group.refines.argument, visit);
            walk_optional_is_or_specs(&group.using, visit);
            walk_optional_clauses(&group.when, visit);
            if let Some(section) = &group.specifies {
                walk_declaration_statement(&section.argument, visit);
            }
            walk_optional_clauses(&group.satisfies, visit);
            walk_optional_requires(&group.requires, visit);
            walk_optional_enables(&group.enables, visit);
            walk_optional_justification(&group.justification, visit);
            walk_optional_properties(&group.properties, visit);
        }
        TopLevelItem::States(group) => {
            walk_optional_is_or_specs(&group.using, visit);
            walk_optional_clauses(&group.when, visit);
            for clause in &group.that.arguments {
                walk_clause(clause, visit);
            }
            walk_optional_requires(&group.requires, visit);
            walk_optional_enables(&group.enables, visit);
            walk_optional_justification(&group.justification, visit);
            walk_optional_properties(&group.properties, visit);
        }
        TopLevelItem::Axiom(group) => {
            walk_theorem_like(
                group.given.as_ref(),
                group.where_.as_ref(),
                &group.then,
                group.iff.as_ref(),
                visit,
            );
            walk_optional_justification(&group.justification, visit);
            walk_optional_properties(&group.properties, visit);
        }
        TopLevelItem::Theorem(group) => {
            walk_theorem_like(
                group.given.as_ref(),
                group.where_.as_ref(),
                &group.then,
                group.iff.as_ref(),
                visit,
            );
            walk_optional_justification(&group.justification, visit);
            walk_optional_properties(&group.properties, visit);
        }
        TopLevelItem::Conjecture(group) => {
            walk_theorem_like(
                group.given.as_ref(),
                group.where_.as_ref(),
                &group.then,
                group.iff.as_ref(),
                visit,
            );
            walk_optional_justification(&group.justification, visit);
        }
        TopLevelItem::Example(group) => {
            for item in &group.example.arguments {
                if let ExampleItem::Clause(clause) = item {
                    walk_clause(clause, visit);
                }
            }
            walk_optional_justification(&group.justification, visit);
        }
        TopLevelItem::Specify(group) => {
            for item in &group.specify.arguments {
                walk_specify_item(item, visit);
            }
        }
        TopLevelItem::Relation(group) => {
            walk_optional_is_or_specs(&group.using, visit);
            let (first, second) = group.endpoints.subjects();
            walk_relation_subject(first, visit);
            walk_relation_subject(second, visit);
            walk_optional_clauses(&group.when, visit);
            if let Some(RelationSpecifies::Statement(clause)) =
                group.specifies.as_ref().map(|m| &m.argument)
            {
                walk_clause(clause, visit);
            }
            walk_optional_justification(&group.justification, visit);
        }
        TopLevelItem::Equivalent(group) => {
            walk_optional_is_or_specs(&group.using, visit);
            walk_optional_clauses(&group.when, visit);
            for expression in &group.to.arguments {
                walk_expression(expression, visit);
            }
            walk_optional_justification(&group.justification, visit);
        }
        TopLevelItem::Views(group) => {
            walk_optional_is_or_specs(&group.using, visit);
            walk_optional_clauses(&group.when, visit);
            match &group.endpoints {
                ViewsEndpoints::Directed { from, where_, to } => {
                    walk_declaration_statement(&from.argument, visit);
                    walk_optional_clauses(where_, visit);
                    walk_declaration_statement(&to.argument, visit);
                }
                ViewsEndpoints::Bidirectional {
                    between,
                    between_where,
                    and_,
                    and_where,
                } => {
                    walk_declaration_statement(&between.argument, visit);
                    walk_optional_clauses(between_where, visit);
                    walk_declaration_statement(&and_.argument, visit);
                    walk_optional_clauses(and_where, visit);
                }
            }
            if let Some(through) = &group.through {
                for statement in &through.arguments {
                    walk_declaration_statement(statement, visit);
                }
            }
            if let Some(means) = &group.means {
                for clause in &means.arguments {
                    walk_clause(clause, visit);
                }
            }
            walk_optional_justification(&group.justification, visit);
        }
        TopLevelItem::Title(_)
        | TopLevelItem::SectionTitle(_)
        | TopLevelItem::SubsectionTitle(_)
        | TopLevelItem::Text(_)
        | TopLevelItem::Writing(_)
        | TopLevelItem::Person(_)
        | TopLevelItem::Resource(_)
        | TopLevelItem::Topic(_) => {}
    }
}

pub(in crate::backend::semantic) fn walk_theorem_like(
    given: Option<&GivenSection>,
    where_: Option<&WhereSection>,
    then: &ThenSection,
    iff: Option<&IffSection>,
    visit: &mut impl FnMut(&SignatureShape),
) {
    if let Some(section) = given {
        for statement in &section.arguments {
            walk_declaration_statement(statement, visit);
        }
    }
    if let Some(section) = where_ {
        for clause in &section.arguments {
            walk_clause(clause, visit);
        }
    }
    for clause in &then.arguments {
        walk_clause(clause, visit);
    }
    if let Some(section) = iff {
        for clause in &section.arguments {
            walk_clause(clause, visit);
        }
    }
}

// =============================================================================

/// Walks the items of a `Defines:`/`Realizes:` `specifies:` section.
fn walk_optional_specifies(
    specifies: &Option<DefinesSpecifiesSection>,
    visit: &mut impl FnMut(&SignatureShape),
) {
    if let Some(section) = specifies {
        for item in &section.arguments {
            walk_is_or_via_item(item, visit);
        }
    }
}

/// Walks the `JustificationEntry` items of an optional `Appendix: . justification:`
/// section so their command references are reference-validated like any other clause content.
fn walk_optional_justification(
    justification: &Option<JustificationSection>,
    visit: &mut impl FnMut(&SignatureShape),
) {
    if let Some(section) = justification {
        for entry in &section.arguments {
            walk_justification_entry(entry, visit);
        }
    }
}

fn walk_anonymous_binary_pattern(
    pattern: &AnonymousBinaryPattern,
    visit: &mut impl FnMut(&SignatureShape),
) {
    match pattern {
        AnonymousBinaryPattern::InfixCommand(cmd) => {
            let shape = shape_for_infix_command(cmd);
            visit(&shape);
            for arg in infix_command_arguments(cmd) {
                walk_expression(arg, visit);
            }
        }
        AnonymousBinaryPattern::InfixSpec(spec) => {
            let shape = shape_for_infix_spec(spec);
            visit(&shape);
            walk_infix_spec_arguments(spec, visit);
        }
        AnonymousBinaryPattern::PrefixCommand(cmd) => {
            let shape = shape_for_command_expression(cmd);
            visit(&shape);
            for arg in command_expression_arguments(cmd) {
                if !matches!(&arg.kind, ExpressionKind::Name(n) if n == "mlg__anon_l" || n == "mlg__anon_r") {
                    walk_expression(arg, visit);
                }
            }
        }
        AnonymousBinaryPattern::BinaryOperator(_)
        | AnonymousBinaryPattern::QuotedSpec { .. }
        | AnonymousBinaryPattern::FunctionCall(_) => {}
    }
}

fn walk_property_entry(entry: &PropertyEntry, visit: &mut impl FnMut(&SignatureShape)) {
    match &entry.kind {
        PropertyKind::ConverseOf(pat) | PropertyKind::StrictOf(pat) => {
            walk_anonymous_binary_pattern(pat, visit);
        }
        PropertyKind::Identity(expr) => {
            walk_expression(expr, visit);
        }
        PropertyKind::Unary(_) => {}
    }
    for citation in &entry.by {
        if let JustificationCitation::Expression(expr) = citation {
            walk_expression(expr, visit);
        }
    }
}

fn walk_optional_properties(
    properties: &Option<PropertiesSection>,
    visit: &mut impl FnMut(&SignatureShape),
) {
    if let Some(section) = properties {
        for entry in &section.arguments {
            match entry {
                PropertyGroupEntry::Property(prop) => walk_property_entry(prop, visit),
                PropertyGroupEntry::ForTarget(targeted) => {
                    walk_anonymous_binary_pattern(&targeted.target, visit);
                    for prop in &targeted.properties {
                        walk_property_entry(prop, visit);
                    }
                }
                PropertyGroupEntry::Automatic => {}
            }
        }
    }
}

/// Walks one endpoint of a `Relation:`. Only a declared subject introduces
/// symbols; a quoted reference (a topic or a definition signature) names an
/// external target and contributes none.
fn walk_relation_subject(subject: &RelationSubject, visit: &mut impl FnMut(&SignatureShape)) {
    match subject {
        RelationSubject::Declaration(statement) => walk_declaration_statement(statement, visit),
        RelationSubject::Reference(_) => {}
    }
}

fn walk_declares_target(target: &DeclaresTarget, visit: &mut impl FnMut(&SignatureShape)) {
    match target {
        DeclaresTarget::Form(form) => walk_form_or_declaration(form, visit),
        DeclaresTarget::Declaration(statement) => walk_declaration_statement(statement, visit),
    }
}
