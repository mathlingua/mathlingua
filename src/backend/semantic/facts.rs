use std::collections::{HashMap, VecDeque};

use super::euf::{
    EufStore, alpha_normalize_expression, alpha_normalize_expression_key, binary_operator_symbol,
    insert_alpha_binding, unwrap_expr,
};
use super::*;

/// Propositional connective role derived directly from a `States:` item's
/// `that:` block (zero hardcoded operator names — Q3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StatesConnective {
    /// Unary negation (`that: not: P` or `that: \\not{P}`).
    Not,
    /// Binary conjunction (`that: allOf: P, Q` or multiple `that:` clauses `P, Q`
    /// or `\\and{P; Q}` / `\\allOf{P; Q}`). Short-circuits left-to-right.
    AllOf,
    /// Binary disjunction (`that: anyOf: P, Q` or `\\or{P; Q}` / `\\anyOf{P; Q}`).
    /// Short-circuits assuming `not: left` in `right`.
    AnyOf,
    /// Binary exclusive disjunction (`that: oneOf: P, Q` or `\\oneOf{P; Q}`).
    OneOf,
    /// Binary implication (`that: if: P / then: Q` -> `left_premise = true`;
    /// `that: if: Q / then: P` -> `left_premise = false`).
    If { left_premise: bool },
    /// Binary equivalence (`that: have: P / iff: Q`, `iff: P / then: Q`,
    /// `equivalently: P, Q`, or `\\have{P}:iff{Q}`). Checks operands independently.
    Iff,
}

/// Classifies a `States:` item's propositional connective / short-circuit flow
/// directly from its `that:` block without hardcoding any operator name.
pub(super) fn classify_states_connective(
    group: &StatesGroup,
    parameters: &[String],
) -> Option<StatesConnective> {
    let clauses = &group.that.arguments;
    if parameters.len() == 1 {
        let p = &parameters[0];
        if clauses.len() == 1 {
            return classify_unary_that_clause(&clauses[0], p);
        }
        return None;
    }
    if parameters.len() == 2 {
        let p = &parameters[0];
        let q = &parameters[1];
        if clauses.len() == 2
            && clause_is_bare_name(&clauses[0], p)
            && clause_is_bare_name(&clauses[1], q)
        {
            return Some(StatesConnective::AllOf);
        }
        if clauses.len() == 1 {
            return classify_binary_that_clause(&clauses[0], p, q);
        }
    }
    None
}

fn clause_is_bare_name(clause: &Clause, expected: &str) -> bool {
    match clause {
        Clause::Expression(expr) => {
            matches!(&unwrap_expr(expr).kind, ExpressionKind::Name(name) if name == expected)
        }
        Clause::Declaration(stmt) => {
            stmt.expansion.is_none()
                && stmt.definition.is_none()
                && stmt.relation.is_none()
                && primary_subject_key(&stmt.subject) == expected
        }
        _ => false,
    }
}

fn classify_unary_that_clause(clause: &Clause, p: &str) -> Option<StatesConnective> {
    match clause {
        Clause::Not(group) if clause_is_bare_name(&group.not.argument, p) => {
            Some(StatesConnective::Not)
        }
        Clause::Expression(expr) => {
            let ExpressionKind::BuiltinCommand(cmd) = &unwrap_expr(expr).kind else {
                return None;
            };
            if format_chain(&cmd.chain) == "not"
                && cmd.tail.is_empty()
                && cmd.head_args.len() == 1
                && cmd.head_args[0].arguments.len() == 1
                && builtin_arg_is_name(&cmd.head_args[0].arguments[0], p)
            {
                Some(StatesConnective::Not)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn classify_binary_that_clause(clause: &Clause, p: &str, q: &str) -> Option<StatesConnective> {
    match clause {
        Clause::AllOf(group)
            if group.all_of.arguments.len() == 2
                && clause_is_bare_name(&group.all_of.arguments[0], p)
                && clause_is_bare_name(&group.all_of.arguments[1], q) =>
        {
            Some(StatesConnective::AllOf)
        }
        Clause::AnyOf(group)
            if group.any_of.arguments.len() == 2
                && clause_is_bare_name(&group.any_of.arguments[0], p)
                && clause_is_bare_name(&group.any_of.arguments[1], q) =>
        {
            Some(StatesConnective::AnyOf)
        }
        Clause::OneOf(group)
            if group.one_of.arguments.len() == 2
                && clause_is_bare_name(&group.one_of.arguments[0], p)
                && clause_is_bare_name(&group.one_of.arguments[1], q) =>
        {
            Some(StatesConnective::OneOf)
        }
        Clause::If(group)
            if group.if_.arguments.len() == 1 && group.then.arguments.len() == 1 =>
        {
            if clause_is_bare_name(&group.if_.arguments[0], p)
                && clause_is_bare_name(&group.then.arguments[0], q)
            {
                Some(StatesConnective::If { left_premise: true })
            } else if clause_is_bare_name(&group.if_.arguments[0], q)
                && clause_is_bare_name(&group.then.arguments[0], p)
            {
                Some(StatesConnective::If {
                    left_premise: false,
                })
            } else {
                None
            }
        }
        Clause::Iff(group)
            if group.iff.arguments.len() == 1
                && group.then.arguments.len() == 1
                && ((clause_is_bare_name(&group.iff.arguments[0], p)
                    && clause_is_bare_name(&group.then.arguments[0], q))
                    || (clause_is_bare_name(&group.iff.arguments[0], q)
                        && clause_is_bare_name(&group.then.arguments[0], p))) =>
        {
            Some(StatesConnective::Iff)
        }
        Clause::Equivalently(group)
            if group.equivalently.arguments.len() == 2
                && ((clause_is_bare_name(&group.equivalently.arguments[0], p)
                    && clause_is_bare_name(&group.equivalently.arguments[1], q))
                    || (clause_is_bare_name(&group.equivalently.arguments[0], q)
                        && clause_is_bare_name(&group.equivalently.arguments[1], p))) =>
        {
            Some(StatesConnective::Iff)
        }
        Clause::Expression(expr) => {
            let ExpressionKind::BuiltinCommand(cmd) = &unwrap_expr(expr).kind else {
                return None;
            };
            match format_chain(&cmd.chain).as_str() {
                "and" | "allOf"
                    if cmd.tail.is_empty()
                        && cmd.head_args.len() == 1
                        && cmd.head_args[0].arguments.len() == 2
                        && builtin_arg_is_name(&cmd.head_args[0].arguments[0], p)
                        && builtin_arg_is_name(&cmd.head_args[0].arguments[1], q) =>
                {
                    Some(StatesConnective::AllOf)
                }
                "or" | "anyOf"
                    if cmd.tail.is_empty()
                        && cmd.head_args.len() == 1
                        && cmd.head_args[0].arguments.len() == 2
                        && builtin_arg_is_name(&cmd.head_args[0].arguments[0], p)
                        && builtin_arg_is_name(&cmd.head_args[0].arguments[1], q) =>
                {
                    Some(StatesConnective::AnyOf)
                }
                "oneOf"
                    if cmd.tail.is_empty()
                        && cmd.head_args.len() == 1
                        && cmd.head_args[0].arguments.len() == 2
                        && builtin_arg_is_name(&cmd.head_args[0].arguments[0], p)
                        && builtin_arg_is_name(&cmd.head_args[0].arguments[1], q) =>
                {
                    Some(StatesConnective::OneOf)
                }
                "if" if cmd.head_args.len() == 1
                    && cmd.head_args[0].arguments.len() == 1
                    && cmd.tail.len() == 1
                    && format_chain(&cmd.tail[0].chain) == "then"
                    && cmd.tail[0].args.len() == 1
                    && cmd.tail[0].args[0].arguments.len() == 1 =>
                {
                    let a = &cmd.head_args[0].arguments[0];
                    let b = &cmd.tail[0].args[0].arguments[0];
                    if builtin_arg_is_name(a, p) && builtin_arg_is_name(b, q) {
                        Some(StatesConnective::If { left_premise: true })
                    } else if builtin_arg_is_name(a, q) && builtin_arg_is_name(b, p) {
                        Some(StatesConnective::If {
                            left_premise: false,
                        })
                    } else {
                        None
                    }
                }
                "have"
                    if cmd.head_args.len() == 1
                        && cmd.head_args[0].arguments.len() == 1
                        && cmd.tail.len() == 1
                        && format_chain(&cmd.tail[0].chain) == "iff"
                        && cmd.tail[0].args.len() == 1
                        && cmd.tail[0].args[0].arguments.len() == 1 =>
                {
                    let a = &cmd.head_args[0].arguments[0];
                    let b = &cmd.tail[0].args[0].arguments[0];
                    if (builtin_arg_is_name(a, p) && builtin_arg_is_name(b, q))
                        || (builtin_arg_is_name(a, q) && builtin_arg_is_name(b, p))
                    {
                        Some(StatesConnective::Iff)
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn builtin_arg_is_name(arg: &BuiltinCommandArgument, expected: &str) -> bool {
    match arg {
        BuiltinCommandArgument::Expression(expr) => {
            matches!(&unwrap_expr(expr).kind, ExpressionKind::Name(n) if n == expected)
        }
        BuiltinCommandArgument::Text(text) => text.trim() == expected,
        _ => false,
    }
}

/// Quantifier kind for alpha-normalized quantified propositions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum QuantifierKind {
    ForAll,
    ForArbitrary,
    Exists,
    ExistsUnique,
}

/// Structured non-typing atomic proposition (comparisons, command predicates,
/// freshness, or fallback expression key).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum AtomFact {
    Binary {
        operator: String,
        left: String,
        right: String,
    },
    Command {
        signature: String,
        args: Vec<String>,
    },
    InfixCommand {
        signature: String,
        args: Vec<String>,
    },
    FreshFor {
        symbol: String,
        target: String,
    },
    Expr(String),
}

/// Generalized normalized mathematical proposition stored in `TypeContext`
/// alongside the 6 existing `TypeFact` variants (Stage 3).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum PropFact {
    Type(TypeFact),
    Eq {
        left: String,
        right: String,
    },
    Neq {
        left: String,
        right: String,
    },
    Not(Box<PropFact>),
    AllOf(Vec<PropFact>),
    AnyOf(Vec<PropFact>),
    OneOf(Vec<PropFact>),
    If {
        premises: Vec<PropFact>,
        conclusions: Vec<PropFact>,
    },
    Iff {
        left: Box<PropFact>,
        right: Box<PropFact>,
    },
    Quantified {
        kind: QuantifierKind,
        arity: usize,
        binder_facts: Vec<PropFact>,
        conditions: Vec<PropFact>,
        body: Vec<PropFact>,
    },
    Atom(AtomFact),
}

impl PropFact {
    /// Normalizes a negation using double-negation elimination, `=`/`!=`
    /// duality, and De Morgan laws.
    pub(super) fn negate(self) -> PropFact {
        match self {
            PropFact::Not(inner) => *inner,
            PropFact::Eq { left, right } => PropFact::Neq { left, right },
            PropFact::Neq { left, right } => PropFact::Eq { left, right },
            PropFact::AllOf(items) => {
                if items.len() == 1 {
                    items.into_iter().next().unwrap().negate()
                } else {
                    PropFact::AnyOf(items.into_iter().map(PropFact::negate).collect())
                }
            }
            PropFact::AnyOf(items) => {
                if items.len() == 1 {
                    items.into_iter().next().unwrap().negate()
                } else {
                    PropFact::AllOf(items.into_iter().map(PropFact::negate).collect())
                }
            }
            PropFact::If {
                mut premises,
                conclusions,
            } => {
                premises.push(conjunction(conclusions).negate());
                conjunction(premises)
            }
            other => PropFact::Not(Box::new(other)),
        }
    }
}

pub(super) fn conjunction(mut items: Vec<PropFact>) -> PropFact {
    let mut flat = Vec::new();
    for item in items.drain(..) {
        match item {
            PropFact::AllOf(nested) => flat.extend(nested),
            other => flat.push(other),
        }
    }
    if flat.len() == 1 {
        flat.pop().unwrap()
    } else {
        PropFact::AllOf(flat)
    }
}

/// Checks whether two `TypeFact`s are equal modulo EUF congruence closure.
pub(super) fn type_facts_euf_equal(a: &TypeFact, b: &TypeFact, euf: &EufStore) -> bool {
    if a == b {
        return true;
    }
    if euf.is_empty() {
        return false;
    }
    match (a, b) {
        (
            TypeFact::Is {
                subject: s1,
                ty: t1,
                signature: sig1,
            },
            TypeFact::Is {
                subject: s2,
                ty: t2,
                signature: sig2,
            },
        ) => sig1 == sig2 && euf.are_equal_keys(s1, s2) && euf.are_equal_keys(t1, t2),
        (
            TypeFact::Spec {
                subject: s1,
                operator: o1,
                target: t1,
            },
            TypeFact::Spec {
                subject: s2,
                operator: o2,
                target: t2,
            },
        ) => o1 == o2 && euf.are_equal_keys(s1, s2) && euf.are_equal_keys(t1, t2),
        (
            TypeFact::InfixSpec {
                subject: s1,
                signature: sig1,
                args: a1,
                target: t1,
            },
            TypeFact::InfixSpec {
                subject: s2,
                signature: sig2,
                args: a2,
                target: t2,
            },
        ) => {
            sig1 == sig2
                && a1.len() == a2.len()
                && euf.are_equal_keys(s1, s2)
                && euf.are_equal_keys(t1, t2)
                && a1.iter().zip(a2).all(|(x, y)| euf.are_equal_keys(x, y))
        }
        (
            TypeFact::RefinedIs {
                subject: s1,
                ty: t1,
                signature: sig1,
                base_ty: bt1,
                base_signature: bsig1,
            },
            TypeFact::RefinedIs {
                subject: s2,
                ty: t2,
                signature: sig2,
                base_ty: bt2,
                base_signature: bsig2,
            },
        ) => {
            sig1 == sig2
                && bsig1 == bsig2
                && euf.are_equal_keys(s1, s2)
                && euf.are_equal_keys(t1, t2)
                && euf.are_equal_keys(bt1, bt2)
        }
        (
            TypeFact::MemberOf {
                subject: s1,
                collection: c1,
            },
            TypeFact::MemberOf {
                subject: s2,
                collection: c2,
            },
        ) => euf.are_equal_keys(s1, s2) && euf.are_equal_keys(c1, c2),
        (
            TypeFact::FunctionType {
                subject: s1,
                inputs: i1,
                output: o1,
                variadic_input: v1,
            },
            TypeFact::FunctionType {
                subject: s2,
                inputs: i2,
                output: o2,
                variadic_input: v2,
            },
        ) => {
            v1 == v2
                && i1.len() == i2.len()
                && euf.are_equal_keys(s1, s2)
                && fn_spec_euf_equal(o1, o2, euf)
                && i1
                    .iter()
                    .zip(i2)
                    .all(|(x, y)| fn_spec_euf_equal(x, y, euf))
        }
        _ => false,
    }
}

fn fn_spec_euf_equal(a: &FunctionTypeFactSpec, b: &FunctionTypeFactSpec, euf: &EufStore) -> bool {
    match (a, b) {
        (
            FunctionTypeFactSpec::Is {
                ty: t1,
                signature: s1,
            },
            FunctionTypeFactSpec::Is {
                ty: t2,
                signature: s2,
            },
        ) => s1 == s2 && euf.are_equal_keys(t1, t2),
        (
            FunctionTypeFactSpec::Spec {
                operator: o1,
                target: t1,
            },
            FunctionTypeFactSpec::Spec {
                operator: o2,
                target: t2,
            },
        ) => o1 == o2 && euf.are_equal_keys(t1, t2),
        _ => false,
    }
}

/// Checks whether two normalized `PropFact`s are equal modulo EUF congruence,
/// symmetry of `=`/`!=`/`iff`, and alpha-equivalence.
pub(super) fn prop_facts_euf_equal(a: &PropFact, b: &PropFact, euf: &EufStore) -> bool {
    if a == b {
        return true;
    }
    match (a, b) {
        (PropFact::Type(t1), PropFact::Type(t2)) => type_facts_euf_equal(t1, t2, euf),
        (
            PropFact::Eq {
                left: l1,
                right: r1,
            },
            PropFact::Eq {
                left: l2,
                right: r2,
            },
        )
        | (
            PropFact::Neq {
                left: l1,
                right: r1,
            },
            PropFact::Neq {
                left: l2,
                right: r2,
            },
        ) => {
            (euf.are_equal_keys(l1, l2) && euf.are_equal_keys(r1, r2))
                || (euf.are_equal_keys(l1, r2) && euf.are_equal_keys(r1, l2))
        }
        (PropFact::Not(x), PropFact::Not(y)) => prop_facts_euf_equal(x, y, euf),
        (PropFact::AllOf(xs), PropFact::AllOf(ys))
        | (PropFact::AnyOf(xs), PropFact::AnyOf(ys))
        | (PropFact::OneOf(xs), PropFact::OneOf(ys)) => {
            xs.len() == ys.len()
                && xs
                    .iter()
                    .zip(ys)
                    .all(|(x, y)| prop_facts_euf_equal(x, y, euf))
        }
        (
            PropFact::If {
                premises: p1,
                conclusions: c1,
            },
            PropFact::If {
                premises: p2,
                conclusions: c2,
            },
        ) => {
            p1.len() == p2.len()
                && c1.len() == c2.len()
                && p1
                    .iter()
                    .zip(p2)
                    .all(|(x, y)| prop_facts_euf_equal(x, y, euf))
                && c1
                    .iter()
                    .zip(c2)
                    .all(|(x, y)| prop_facts_euf_equal(x, y, euf))
        }
        (
            PropFact::Iff {
                left: l1,
                right: r1,
            },
            PropFact::Iff {
                left: l2,
                right: r2,
            },
        ) => {
            (prop_facts_euf_equal(l1, l2, euf) && prop_facts_euf_equal(r1, r2, euf))
                || (prop_facts_euf_equal(l1, r2, euf) && prop_facts_euf_equal(r1, l2, euf))
        }
        (
            PropFact::Quantified {
                kind: k1,
                arity: a1,
                binder_facts: bf1,
                conditions: c1,
                body: b1,
            },
            PropFact::Quantified {
                kind: k2,
                arity: a2,
                binder_facts: bf2,
                conditions: c2,
                body: b2,
            },
        ) => {
            k1 == k2
                && a1 == a2
                && bf1.len() == bf2.len()
                && c1.len() == c2.len()
                && b1.len() == b2.len()
                && bf1
                    .iter()
                    .zip(bf2)
                    .all(|(x, y)| prop_facts_euf_equal(x, y, euf))
                && c1
                    .iter()
                    .zip(c2)
                    .all(|(x, y)| prop_facts_euf_equal(x, y, euf))
                && b1
                    .iter()
                    .zip(b2)
                    .all(|(x, y)| prop_facts_euf_equal(x, y, euf))
        }
        (PropFact::Atom(a1), PropFact::Atom(a2)) => atom_facts_euf_equal(a1, a2, euf),
        _ => false,
    }
}

fn atom_facts_euf_equal(a: &AtomFact, b: &AtomFact, euf: &EufStore) -> bool {
    if a == b {
        return true;
    }
    match (a, b) {
        (
            AtomFact::Binary {
                operator: o1,
                left: l1,
                right: r1,
            },
            AtomFact::Binary {
                operator: o2,
                left: l2,
                right: r2,
            },
        ) => o1 == o2 && euf.are_equal_keys(l1, l2) && euf.are_equal_keys(r1, r2),
        (
            AtomFact::Command {
                signature: s1,
                args: a1,
            },
            AtomFact::Command {
                signature: s2,
                args: a2,
            },
        )
        | (
            AtomFact::InfixCommand {
                signature: s1,
                args: a1,
            },
            AtomFact::InfixCommand {
                signature: s2,
                args: a2,
            },
        ) => {
            s1 == s2
                && a1.len() == a2.len()
                && a1.iter().zip(a2).all(|(x, y)| euf.are_equal_keys(x, y))
        }
        (
            AtomFact::FreshFor {
                symbol: s1,
                target: t1,
            },
            AtomFact::FreshFor {
                symbol: s2,
                target: t2,
            },
        ) => euf.are_equal_keys(s1, s2) && euf.are_equal_keys(t1, t2),
        (AtomFact::Expr(e1), AtomFact::Expr(e2)) => euf.are_equal_keys(e1, e2),
        _ => false,
    }
}

/// Local propositional fact store supporting direct structural rules and
/// bounded unit propagation (Q3.1).
#[derive(Clone, Debug, Default)]
pub(super) struct FactStore {
    facts: Vec<PropFact>,
    has_compound_rules: bool,
}

impl FactStore {
    pub(super) fn has_compound_rules(&self) -> bool {
        self.has_compound_rules
    }

    pub(super) fn push_direct_type_fact(&mut self, fact: TypeFact) {
        let prop = PropFact::Type(fact);
        if !self.facts.contains(&prop) {
            self.facts.push(prop);
        }
    }

    pub(super) fn contains(&self, goal: &PropFact, euf: &EufStore) -> bool {
        match goal {
            PropFact::Eq { left, right } if euf.are_equal_keys(left, right) => return true,
            _ => {}
        }
        self.facts
            .iter()
            .any(|fact| prop_facts_euf_equal(fact, goal, euf))
    }

    /// Adds a proposition to the store, updates `euf` on equalities, and runs
    /// bounded local unit propagation (conjunction splitting, double negation,
    /// De Morgan, Modus Ponens / Modus Tollens, `iff:`, disjunctive elimination).
    ///
    /// Returns any newly derived positive `TypeFact`s so `TypeContext` can add
    /// them to its typing fact list immediately.
    pub(super) fn assume_fact(&mut self, fact: PropFact, euf: &mut EufStore) -> Vec<TypeFact> {
        let mut queue = VecDeque::new();
        queue.push_back(fact);
        let mut derived_types = Vec::new();
        let mut steps = 0usize;

        while let Some(item) = queue.pop_front() {
            steps += 1;
            if steps > 512 {
                break;
            }
            match item {
                PropFact::AllOf(subfacts) => {
                    for sub in subfacts {
                        queue.push_back(sub);
                    }
                    continue;
                }
                PropFact::Not(inner) => {
                    let normalized = inner.negate();
                    if !matches!(normalized, PropFact::Not(_)) {
                        queue.push_back(normalized);
                        continue;
                    }
                    if !self.contains(&normalized, euf) {
                        self.facts.push(normalized);
                    }
                }
                PropFact::Eq { left, right } => {
                    euf.merge_keys(&left, &right);
                    let eq_fact = PropFact::Eq { left, right };
                    if !self.facts.iter().any(|f| prop_facts_euf_equal(f, &eq_fact, euf)) {
                        self.facts.push(eq_fact);
                    }
                }
                PropFact::Type(tf) => {
                    let prop = PropFact::Type(tf.clone());
                    if !self.contains(&prop, euf) {
                        self.facts.push(prop);
                        derived_types.push(tf);
                    }
                }
                other => {
                    if matches!(
                        other,
                        PropFact::If { .. }
                            | PropFact::Iff { .. }
                            | PropFact::AnyOf(_)
                            | PropFact::OneOf(_)
                    ) {
                        self.has_compound_rules = true;
                    }
                    if !self.contains(&other, euf) {
                        self.facts.push(other);
                    }
                }
            }

            if !self.has_compound_rules {
                continue;
            }

            // Run one local unit-propagation sweep whenever a new fact enters.
            let mut newly_derived = Vec::new();
            for existing in &self.facts {
                match existing {
                    PropFact::If {
                        premises,
                        conclusions,
                    } => {
                        if !premises.is_empty()
                            && premises.iter().all(|p| self.holds_locally(p, euf))
                        {
                            for c in conclusions {
                                if !self.holds_locally(c, euf) {
                                    newly_derived.push(c.clone());
                                }
                            }
                        } else if premises.len() == 1 && conclusions.len() == 1 {
                            let neg_c = conclusions[0].clone().negate();
                            if self.holds_locally(&neg_c, euf) {
                                let neg_p = premises[0].clone().negate();
                                if !self.holds_locally(&neg_p, euf) {
                                    newly_derived.push(neg_p);
                                }
                            }
                        }
                    }
                    PropFact::Iff { left, right } => {
                        if self.holds_locally(left, euf) && !self.holds_locally(right, euf) {
                            newly_derived.push((**right).clone());
                        } else if self.holds_locally(right, euf) && !self.holds_locally(left, euf) {
                            newly_derived.push((**left).clone());
                        }
                        let neg_l = (**left).clone().negate();
                        let neg_r = (**right).clone().negate();
                        if self.holds_locally(&neg_l, euf) && !self.holds_locally(&neg_r, euf) {
                            newly_derived.push(neg_r);
                        } else if self.holds_locally(&neg_r, euf)
                            && !self.holds_locally(&neg_l, euf)
                        {
                            newly_derived.push(neg_l);
                        }
                    }
                    PropFact::AnyOf(items) if items.len() >= 2 => {
                        let mut unrefuted = None;
                        let mut count = 0usize;
                        for (idx, it) in items.iter().enumerate() {
                            let neg = it.clone().negate();
                            if !self.holds_locally(&neg, euf) {
                                unrefuted = Some(idx);
                                count += 1;
                                if count > 1 {
                                    break;
                                }
                            }
                        }
                        if count == 1
                            && let Some(idx) = unrefuted
                            && !self.holds_locally(&items[idx], euf)
                        {
                            newly_derived.push(items[idx].clone());
                        }
                    }
                    PropFact::OneOf(items) if items.len() >= 2 => {
                        // If one branch holds, all others are negated.
                        if let Some(true_idx) =
                            items.iter().position(|it| self.holds_locally(it, euf))
                        {
                            for (idx, it) in items.iter().enumerate() {
                                if idx != true_idx {
                                    let neg = it.clone().negate();
                                    if !self.holds_locally(&neg, euf) {
                                        newly_derived.push(neg);
                                    }
                                }
                            }
                        } else {
                            // If all but one branch are negated, the remaining one holds.
                            let mut unrefuted = None;
                            let mut count = 0usize;
                            for (idx, it) in items.iter().enumerate() {
                                let neg = it.clone().negate();
                                if !self.holds_locally(&neg, euf) {
                                    unrefuted = Some(idx);
                                    count += 1;
                                    if count > 1 {
                                        break;
                                    }
                                }
                            }
                            if count == 1
                                && let Some(idx) = unrefuted
                                && !self.holds_locally(&items[idx], euf)
                            {
                                newly_derived.push(items[idx].clone());
                            }
                        }
                    }
                    _ => {}
                }
            }
            for derived in newly_derived {
                queue.push_back(derived);
            }
        }

        derived_types
    }

    fn holds_locally(&self, goal: &PropFact, euf: &EufStore) -> bool {
        match goal {
            PropFact::AllOf(items) => items.iter().all(|i| self.holds_locally(i, euf)),
            PropFact::Eq { left, right } => {
                euf.are_equal_keys(left, right) || self.contains(goal, euf)
            }
            _ => self.contains(goal, euf),
        }
    }

    /// Attempts to prove `goal` using direct structural rules, EUF congruence,
    /// alpha-equivalence, and a callback for full `TypeFact` proving (which
    /// handles subtyping, refinements, views, and capabilities).
    pub(super) fn prove(
        &self,
        goal: &PropFact,
        euf: &EufStore,
        type_prover: &impl Fn(&TypeFact) -> bool,
    ) -> bool {
        if self.contains(goal, euf) {
            return true;
        }
        match goal {
            PropFact::Type(tf) => type_prover(tf),
            PropFact::Eq { left, right } => euf.are_equal_keys(left, right),
            PropFact::Neq { left, right } => {
                self.contains(
                    &PropFact::Neq {
                        left: left.clone(),
                        right: right.clone(),
                    },
                    euf,
                )
            }
            PropFact::Not(inner) => {
                let normalized = inner.clone().negate();
                if !matches!(normalized, PropFact::Not(_)) {
                    return self.prove(&normalized, euf, type_prover);
                }
                false
            }
            PropFact::AllOf(items) => items.iter().all(|i| self.prove(i, euf, type_prover)),
            PropFact::AnyOf(items) => items.iter().any(|i| self.prove(i, euf, type_prover)),
            PropFact::If {
                premises,
                conclusions,
            } => {
                let mut local_store = self.clone();
                let mut local_euf = euf.clone();
                for p in premises {
                    local_store.assume_fact(p.clone(), &mut local_euf);
                }
                conclusions
                    .iter()
                    .all(|c| local_store.prove(c, &local_euf, type_prover))
            }
            PropFact::Iff { left, right } => {
                let fwd = PropFact::If {
                    premises: vec![(**left).clone()],
                    conclusions: vec![(**right).clone()],
                };
                let rev = PropFact::If {
                    premises: vec![(**right).clone()],
                    conclusions: vec![(**left).clone()],
                };
                self.prove(&fwd, euf, type_prover) && self.prove(&rev, euf, type_prover)
            }
            PropFact::OneOf(_) | PropFact::Quantified { .. } | PropFact::Atom(_) => false,
        }
    }
}

/// Lowers a Mathlingua `Clause` into a normalized, alpha-equivalent `PropFact`.
pub(super) fn lower_clause_to_prop_fact(
    clause: &Clause,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<PropFact> {
    let mut counter = 0usize;
    lower_clause_inner(clause, context, registry, &HashMap::new(), &mut counter)
}

/// Lowers a Mathlingua `Expression` into a normalized, alpha-equivalent `PropFact`.
pub(super) fn lower_expression_to_prop_fact(
    expression: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Option<PropFact> {
    let mut counter = 0usize;
    lower_expression_inner(expression, context, registry, &HashMap::new(), &mut counter)
}

fn lower_clause_inner(
    clause: &Clause,
    context: &TypeContext,
    registry: &SignatureRegistry,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> Option<PropFact> {
    match clause {
        Clause::Not(group) => Some(
            lower_clause_inner(&group.not.argument, context, registry, renaming, counter)?
                .negate(),
        ),
        Clause::AllOf(group) => {
            let items: Vec<PropFact> = group
                .all_of
                .arguments
                .iter()
                .filter_map(|c| lower_clause_inner(c, context, registry, renaming, counter))
                .collect();
            (!items.is_empty()).then(|| conjunction(items))
        }
        Clause::AnyOf(group) => {
            let items: Vec<PropFact> = group
                .any_of
                .arguments
                .iter()
                .filter_map(|c| lower_clause_inner(c, context, registry, renaming, counter))
                .collect();
            (!items.is_empty()).then(|| {
                if items.len() == 1 {
                    items.into_iter().next().unwrap()
                } else {
                    PropFact::AnyOf(items)
                }
            })
        }
        Clause::OneOf(group) => {
            let items: Vec<PropFact> = group
                .one_of
                .arguments
                .iter()
                .filter_map(|c| lower_clause_inner(c, context, registry, renaming, counter))
                .collect();
            (!items.is_empty()).then_some(PropFact::OneOf(items))
        }
        Clause::If(group) => {
            let premises: Vec<PropFact> = group
                .if_
                .arguments
                .iter()
                .filter_map(|c| lower_clause_inner(c, context, registry, renaming, counter))
                .collect();
            let conclusions: Vec<PropFact> = group
                .then
                .arguments
                .iter()
                .filter_map(|c| lower_clause_inner(c, context, registry, renaming, counter))
                .collect();
            if premises.is_empty() || conclusions.is_empty() {
                None
            } else {
                Some(PropFact::If {
                    premises,
                    conclusions,
                })
            }
        }
        Clause::Iff(group) => {
            let lhs: Vec<PropFact> = group
                .iff
                .arguments
                .iter()
                .filter_map(|c| lower_clause_inner(c, context, registry, renaming, counter))
                .collect();
            let rhs: Vec<PropFact> = group
                .then
                .arguments
                .iter()
                .filter_map(|c| lower_clause_inner(c, context, registry, renaming, counter))
                .collect();
            if lhs.is_empty() || rhs.is_empty() {
                None
            } else {
                Some(PropFact::Iff {
                    left: Box::new(conjunction(lhs)),
                    right: Box::new(conjunction(rhs)),
                })
            }
        }
        Clause::Equivalently(group) => {
            let items: Vec<PropFact> = group
                .equivalently
                .arguments
                .iter()
                .filter_map(|c| lower_clause_inner(c, context, registry, renaming, counter))
                .collect();
            if items.len() == 2 {
                let mut iter = items.into_iter();
                Some(PropFact::Iff {
                    left: Box::new(iter.next().unwrap()),
                    right: Box::new(iter.next().unwrap()),
                })
            } else if items.len() > 2 {
                let mut pairs = Vec::with_capacity(items.len() - 1);
                for win in items.windows(2) {
                    pairs.push(PropFact::Iff {
                        left: Box::new(win[0].clone()),
                        right: Box::new(win[1].clone()),
                    });
                }
                Some(conjunction(pairs))
            } else {
                items.into_iter().next()
            }
        }
        Clause::ForAll(group) => lower_quantified(
            QuantifierKind::ForAll,
            &group.for_all.arguments,
            group.where_.as_ref().map(|w| &w.arguments[..]),
            Some(&group.then.arguments[..]),
            context,
            registry,
            renaming,
            counter,
        ),
        Clause::ForArbitrary(group) => lower_quantified(
            QuantifierKind::ForArbitrary,
            &group.for_arbitrary.arguments,
            group.where_.as_ref().map(|w| &w.arguments[..]),
            Some(&group.then.arguments[..]),
            context,
            registry,
            renaming,
            counter,
        ),
        Clause::Exists(group) => lower_quantified(
            QuantifierKind::Exists,
            &group.exists.arguments,
            group.such_that.as_ref().map(|s| &s.arguments[..]),
            None,
            context,
            registry,
            renaming,
            counter,
        ),
        Clause::ExistsUnique(group) => lower_quantified(
            QuantifierKind::ExistsUnique,
            &group.exists_unique.arguments,
            group.such_that.as_ref().map(|s| &s.arguments[..]),
            None,
            context,
            registry,
            renaming,
            counter,
        ),
        Clause::Declaration(statement) => {
            lower_declaration_to_prop_fact(statement, context, renaming, counter)
        }
        Clause::Expression(expression) => {
            lower_expression_inner(expression, context, registry, renaming, counter)
        }
        Clause::Have(group) => {
            let items: Vec<PropFact> = group
                .have
                .arguments
                .iter()
                .filter_map(|c| lower_clause_inner(c, context, registry, renaming, counter))
                .collect();
            (!items.is_empty()).then(|| conjunction(items))
        }
        Clause::Let(_) | Clause::Piecewise(_) => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_quantified(
    kind: QuantifierKind,
    bindings: &[BindingOrSpec],
    conditions: Option<&[Clause]>,
    body: Option<&[Clause]>,
    context: &TypeContext,
    registry: &SignatureRegistry,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> Option<PropFact> {
    let mut inner_map = renaming.clone();
    let mut arity = 0usize;
    for binding in bindings {
        for sym in binding_or_spec_bound_names(binding) {
            let slot = format!("mlg__b{}", *counter);
            *counter += 1;
            arity += 1;
            insert_alpha_binding(&mut inner_map, &sym, &slot);
        }
    }

    let mut binder_facts = Vec::new();
    for binding in bindings {
        let BindingOrSpec::Declaration(stmt) = binding;
        if let Some(pf) = lower_declaration_to_prop_fact(stmt, context, &inner_map, counter) {
            binder_facts.push(pf);
        }
    }

    let cond_facts = conditions
        .map(|cs| {
            cs.iter()
                .filter_map(|c| lower_clause_inner(c, context, registry, &inner_map, counter))
                .collect()
        })
        .unwrap_or_default();
    let body_facts = body
        .map(|cs| {
            cs.iter()
                .filter_map(|c| lower_clause_inner(c, context, registry, &inner_map, counter))
                .collect()
        })
        .unwrap_or_default();

    Some(PropFact::Quantified {
        kind,
        arity,
        binder_facts,
        conditions: cond_facts,
        body: body_facts,
    })
}

fn binding_or_spec_bound_names(binding: &BindingOrSpec) -> Vec<String> {
    let BindingOrSpec::Declaration(stmt) = binding;
    declaration_subject_keys(stmt)
}

fn lower_declaration_to_prop_fact(
    statement: &DeclarationStatement,
    context: &TypeContext,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> Option<PropFact> {
    let mut parts = Vec::new();
    for fact in facts_from_declaration_statement_in_context(statement, context) {
        let renamed = if renaming.is_empty() {
            context.normalize_fact(&fact)
        } else {
            context.normalize_fact(&substitute_fact(&fact, renaming))
        };
        parts.push(PropFact::Type(renamed));
    }
    if let Some(def) = &statement.definition {
        let lhs_raw = primary_subject_key(&statement.subject);
        let lhs = normalize_key_with_alpha(&lhs_raw, context, renaming);
        let rhs_expr = if renaming.is_empty() {
            def.clone()
        } else {
            alpha_normalize_expression(def, renaming, counter)
        };
        let rhs = context.normalize_key(&effective_key_or_alpha(&rhs_expr, context, renaming));
        parts.push(PropFact::Eq {
            left: lhs,
            right: rhs,
        });
    }
    if parts.is_empty()
        && statement.expansion.is_none()
        && statement.definition.is_none()
        && statement.relation.is_none()
    {
        let raw = primary_subject_key(&statement.subject);
        if !raw.is_empty() {
            return Some(PropFact::Atom(AtomFact::Expr(normalize_key_with_alpha(
                &raw, context, renaming,
            ))));
        }
    }
    (!parts.is_empty()).then(|| conjunction(parts))
}

fn lower_expression_inner(
    expression: &Expression,
    context: &TypeContext,
    registry: &SignatureRegistry,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> Option<PropFact> {
    let expr = unwrap_expr(expression);

    // Expand local item aliases first when no alpha-renaming shadows them.
    if renaming.is_empty() && !context.local_expression_aliases.is_empty() {
        let (expanded, _) = expand_local_aliases_in_expression(expr, context);
        if expanded != *expr {
            let mut child = context.clone();
            child.clear_local_expression_aliases();
            return lower_expression_inner(&expanded, &child, registry, renaming, counter);
        }
    }

    match &expr.kind {
        ExpressionKind::IsNotPredicate { subjects, ty } => {
            let mut parts = Vec::new();
            for subj in subjects {
                let renamed_subj = if renaming.is_empty() {
                    subj.clone()
                } else {
                    alpha_normalize_expression(subj, renaming, counter)
                };
                if let Some(fact) = fact_from_type_assertion_in_context(&renamed_subj, ty, context)
                {
                    let norm = if renaming.is_empty() {
                        context.normalize_fact(&fact)
                    } else {
                        context.normalize_fact(&substitute_fact(&fact, renaming))
                    };
                    parts.push(PropFact::Type(norm).negate());
                }
            }
            (!parts.is_empty()).then(|| conjunction(parts))
        }
        ExpressionKind::IsPredicate { .. }
        | ExpressionKind::SpecPredicate { .. }
        | ExpressionKind::InfixSpecStatement { .. }
        | ExpressionKind::IsType { .. }
        | ExpressionKind::SpecStatement(_)
        | ExpressionKind::MemberOf { .. } => {
            let expr_to_use = if renaming.is_empty() {
                expr.clone()
            } else {
                alpha_normalize_expression(expr, renaming, counter)
            };
            let facts = if is_asserted_predicate_expression(&expr_to_use) {
                asserted_facts_from_expression(&expr_to_use, context)
            } else {
                fact_from_expression_in_context(&expr_to_use, context)
                    .into_iter()
                    .collect()
            };
            let props: Vec<PropFact> = facts
                .into_iter()
                .map(|f| PropFact::Type(context.normalize_fact(&f)))
                .collect();
            (!props.is_empty()).then(|| conjunction(props))
        }
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => {
            let op_text = binary_operator_symbol(operator);
            let l_expr = if renaming.is_empty() {
                (**left).clone()
            } else {
                alpha_normalize_expression(left, renaming, counter)
            };
            let r_expr = if renaming.is_empty() {
                (**right).clone()
            } else {
                alpha_normalize_expression(right, renaming, counter)
            };
            let l_key = context.normalize_key(&effective_key_or_alpha(&l_expr, context, renaming));
            let r_key = context.normalize_key(&effective_key_or_alpha(&r_expr, context, renaming));
            match op_text.as_str() {
                "=" => Some(PropFact::Eq {
                    left: l_key,
                    right: r_key,
                }),
                "!=" => Some(PropFact::Neq {
                    left: l_key,
                    right: r_key,
                }),
                _ => Some(PropFact::Atom(AtomFact::Binary {
                    operator: op_text,
                    left: l_key,
                    right: r_key,
                })),
            }
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            let active = active_infix_command(command, context);
            let shape = shape_for_infix_command(&active);
            let sig = resolved_command_signature(&shape, registry);
            let mids = infix_command_arguments(&active);
            if mids.is_empty()
                && let Some(&connective) = registry.states_connectives.get(&sig)
            {
                let lhs = lower_expression_inner(left, context, registry, renaming, counter)?;
                let rhs = lower_expression_inner(right, context, registry, renaming, counter)?;
                return Some(match connective {
                    StatesConnective::AllOf => conjunction(vec![lhs, rhs]),
                    StatesConnective::AnyOf => PropFact::AnyOf(vec![lhs, rhs]),
                    StatesConnective::OneOf => PropFact::OneOf(vec![lhs, rhs]),
                    StatesConnective::If { left_premise: true } => PropFact::If {
                        premises: vec![lhs],
                        conclusions: vec![rhs],
                    },
                    StatesConnective::If {
                        left_premise: false,
                    } => PropFact::If {
                        premises: vec![rhs],
                        conclusions: vec![lhs],
                    },
                    StatesConnective::Iff => PropFact::Iff {
                        left: Box::new(lhs),
                        right: Box::new(rhs),
                    },
                    StatesConnective::Not => PropFact::Atom(AtomFact::InfixCommand {
                        signature: sig,
                        args: vec![
                            lower_term_key(left, context, renaming, counter),
                            lower_term_key(right, context, renaming, counter),
                        ],
                    }),
                });
            }
            let mut args = vec![lower_term_key(left, context, renaming, counter)];
            for mid in mids {
                args.push(lower_term_key(mid, context, renaming, counter));
            }
            args.push(lower_term_key(right, context, renaming, counter));
            Some(PropFact::Atom(AtomFact::InfixCommand {
                signature: sig,
                args,
            }))
        }
        ExpressionKind::Command(command) => {
            let active = active_command_expression(command, context);
            let shape = shape_for_command_expression(&active);
            let sig = resolved_command_signature(&shape, registry);
            let arg_exprs = command_expression_arguments(&active);
            if arg_exprs.len() == 1
                && registry.states_connectives.get(&sig) == Some(&StatesConnective::Not)
            {
                let inner =
                    lower_expression_inner(arg_exprs[0], context, registry, renaming, counter)?;
                return Some(inner.negate());
            }
            let args = arg_exprs
                .into_iter()
                .map(|a| lower_term_key(a, context, renaming, counter))
                .collect();
            Some(PropFact::Atom(AtomFact::Command {
                signature: sig,
                args,
            }))
        }
        ExpressionKind::BuiltinCommand(command) => {
            lower_builtin_command_to_prop_fact(command, context, registry, renaming, counter)
        }
        ExpressionKind::FreshFor { symbol, target } => Some(PropFact::Atom(AtomFact::FreshFor {
            symbol: lower_term_key(symbol, context, renaming, counter),
            target: lower_term_key(target, context, renaming, counter),
        })),
        _ => {
            let key = lower_term_key(expr, context, renaming, counter);
            Some(PropFact::Atom(AtomFact::Expr(key)))
        }
    }
}

fn lower_builtin_command_to_prop_fact(
    command: &BuiltinCommandExpression,
    context: &TypeContext,
    registry: &SignatureRegistry,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> Option<PropFact> {
    let mut parse_args = |args: &[&BuiltinCommandArgument]| -> Vec<PropFact> {
        args.iter()
            .filter_map(|arg| match arg {
                BuiltinCommandArgument::Expression(e) => {
                    lower_expression_inner(e, context, registry, renaming, counter)
                }
                BuiltinCommandArgument::Declaration(stmt) => {
                    lower_declaration_to_prop_fact(stmt, context, renaming, counter)
                }
                BuiltinCommandArgument::Text(text) => {
                    if let Ok(stmt) =
                        crate::frontend::formulation::parse_ordinary_declaration_statement(text)
                    {
                        lower_declaration_to_prop_fact(&stmt, context, renaming, counter)
                    } else if let Ok(expr) = crate::frontend::formulation::parse_expression(text) {
                        lower_expression_inner(&expr, context, registry, renaming, counter)
                    } else {
                        None
                    }
                }
                BuiltinCommandArgument::LabelRef(_) => None,
            })
            .collect()
    };

    match format_chain(&command.chain).as_str() {
        "not" => {
            let items = parse_args(&builtin_head_arguments(command));
            (items.len() == 1).then(|| items.into_iter().next().unwrap().negate())
        }
        "and" | "allOf" => {
            let items = parse_args(&builtin_head_arguments(command));
            (!items.is_empty()).then(|| conjunction(items))
        }
        "or" | "anyOf" => {
            let items = parse_args(&builtin_head_arguments(command));
            (!items.is_empty()).then(|| {
                if items.len() == 1 {
                    items.into_iter().next().unwrap()
                } else {
                    PropFact::AnyOf(items)
                }
            })
        }
        "oneOf" => {
            let items = parse_args(&builtin_head_arguments(command));
            (!items.is_empty()).then_some(PropFact::OneOf(items))
        }
        "if" => {
            let premises = parse_args(&builtin_head_arguments(command));
            let conclusions = parse_args(&builtin_tail_arguments(command, "then"));
            if premises.is_empty() || conclusions.is_empty() {
                None
            } else {
                Some(PropFact::If {
                    premises,
                    conclusions,
                })
            }
        }
        "have" => {
            let left = parse_args(&builtin_head_arguments(command));
            let right = parse_args(&builtin_tail_arguments(command, "iff"));
            if left.is_empty() || right.is_empty() {
                None
            } else {
                Some(PropFact::Iff {
                    left: Box::new(conjunction(left)),
                    right: Box::new(conjunction(right)),
                })
            }
        }
        "forAll" | "exists" | "existsUnique" => {
            let kind = match format_chain(&command.chain).as_str() {
                "forAll" => QuantifierKind::ForAll,
                "exists" => QuantifierKind::Exists,
                _ => QuantifierKind::ExistsUnique,
            };
            let head_args = builtin_head_arguments(command);
            let mut inner_map = renaming.clone();
            let mut arity = 0usize;
            let mut decls = Vec::new();
            for arg in &head_args {
                let stmt = match arg {
                    BuiltinCommandArgument::Declaration(s) => Some(s.clone()),
                    BuiltinCommandArgument::Text(t) => {
                        crate::frontend::formulation::parse_ordinary_declaration_statement(t).ok()
                    }
                    _ => None,
                };
                if let Some(stmt) = stmt {
                    for sym in declaration_subject_keys(&stmt) {
                        let slot = format!("mlg__b{}", *counter);
                        *counter += 1;
                        arity += 1;
                        insert_alpha_binding(&mut inner_map, &sym, &slot);
                    }
                    decls.push(stmt);
                }
            }
            let binder_facts: Vec<PropFact> = decls
                .iter()
                .filter_map(|s| lower_declaration_to_prop_fact(s, context, &inner_map, counter))
                .collect();
            let cond_tail = if kind == QuantifierKind::ForAll {
                "where"
            } else {
                "suchThat"
            };
            let parse_inner = |args: &[&BuiltinCommandArgument],
                               map: &HashMap<String, String>,
                               cnt: &mut usize|
             -> Vec<PropFact> {
                args.iter()
                    .filter_map(|arg| match arg {
                        BuiltinCommandArgument::Expression(e) => {
                            lower_expression_inner(e, context, registry, map, cnt)
                        }
                        BuiltinCommandArgument::Declaration(s) => {
                            lower_declaration_to_prop_fact(s, context, map, cnt)
                        }
                        BuiltinCommandArgument::Text(t) => {
                            if let Ok(e) = crate::frontend::formulation::parse_expression(t) {
                                lower_expression_inner(&e, context, registry, map, cnt)
                            } else {
                                None
                            }
                        }
                        BuiltinCommandArgument::LabelRef(_) => None,
                    })
                    .collect()
            };
            let conditions = parse_inner(
                &builtin_tail_arguments(command, cond_tail),
                &inner_map,
                counter,
            );
            let body = if kind == QuantifierKind::ForAll {
                parse_inner(&builtin_tail_arguments(command, "then"), &inner_map, counter)
            } else {
                Vec::new()
            };
            Some(PropFact::Quantified {
                kind,
                arity,
                binder_facts,
                conditions,
                body,
            })
        }
        _ => None,
    }
}

fn lower_term_key(
    expression: &Expression,
    context: &TypeContext,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> String {
    let expr = if renaming.is_empty() {
        expression.clone()
    } else {
        alpha_normalize_expression(expression, renaming, counter)
    };
    context.normalize_key(&effective_key_or_alpha(&expr, context, renaming))
}

fn effective_key_or_alpha(
    expression: &Expression,
    context: &TypeContext,
    renaming: &HashMap<String, String>,
) -> String {
    if !renaming.is_empty() {
        return key_for_expression(unwrap_expr(expression));
    }
    let expr = unwrap_expr(expression);
    match &expr.kind {
        ExpressionKind::Set(_) | ExpressionKind::Mapping { .. } => {
            alpha_normalize_expression_key(expr)
        }
        _ => {
            let key = key_for_expression(expr);
            context.reduce_value_for_in_key(&key)
        }
    }
}

fn normalize_key_with_alpha(
    key: &str,
    context: &TypeContext,
    renaming: &HashMap<String, String>,
) -> String {
    if let Some(mapped) = renaming.get(key) {
        return mapped.clone();
    }
    context.normalize_key(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::formulation::parse_expression;
    use crate::frontend::structural::parse_document;

    fn parse_clause_str(source: &str) -> Clause {
        let wrapped = format!(
            "Theorem:\nthen:\n{source}\nId: \"11111111-1111-4111-8111-111111111111\"\n"
        );
        let mut log = EventLog::new();
        let doc = parse_document(&wrapped, &mut log);
        assert!(
            !log.has_errors(),
            "failed to parse test clause:\n{source}\nerrors: {:?}",
            log.events()
        );
        let TopLevelItem::Theorem(thm) = &doc.items[0] else {
            panic!("expected Theorem");
        };
        thm.then.arguments[0].clone()
    }

    #[test]
    fn euf_congruence_closure_and_alpha_equivalence() {
        let mut euf = EufStore::default();
        // Symmetry, transitivity, function congruence, function-symbol congruence.
        euf.merge_keys("a", "b");
        euf.merge_keys("b", "c");
        assert!(euf.are_equal_keys("a", "c"));
        assert!(euf.are_equal_keys("c", "a"));
        assert!(euf.are_equal_keys("f(a)", "f(c)"));
        assert!(euf.are_equal_keys("g(f(a))", "g(f(c))"));
        assert!(euf.are_equal_keys("a + x", "c + x"));
        assert!(euf.are_equal_keys("M.a", "M.a"));
        assert!(!euf.are_equal_keys("a", "d"));

        // Congruence with an already-asserted equation: a = b & f(b) = k => f(a) = k.
        euf.merge_keys("f(b)", "k");
        assert!(euf.are_equal_keys("f(a)", "k"));
        assert!(euf.are_equal_keys("g(f(a))", "g(k)"));

        // Function-symbol equality: f = h => f(x) = h(x).
        euf.merge_keys("f", "h");
        assert!(euf.are_equal_keys("f(x)", "h(x)"));
        assert!(euf.are_equal_keys("h(c)", "k"));

        // Member and index congruence.
        euf.merge_keys("M", "N");
        euf.merge_keys("i", "j");
        assert!(euf.are_equal_keys("M.X", "N.X"));
        assert!(euf.are_equal_keys("v[i]", "v[j]"));

        // Set-builder and mapping alpha-equivalence.
        let s1 = parse_expression(r#"{x_ : x_ "in" A | x_ > 0}"#).unwrap();
        let s2 = parse_expression(r#"{y_ : y_ "in" A | y_ > 0}"#).unwrap();
        assert!(euf.are_equal_expressions(&s1, &s2));

        let m1 = parse_expression(r#"(x_) => x_ + 1"#).unwrap();
        let m2 = parse_expression(r#"(y_) => y_ + 1"#).unwrap();
        assert!(euf.are_equal_expressions(&m1, &m2));
    }

    #[test]
    fn propositional_closure_and_quantifier_alpha_equivalence() {
        let registry = SignatureRegistry::default();
        let mut ctx = TypeContext::default();

        // Alpha-equivalent quantifiers + EUF on free variables!
        ctx.assume_clause_props(&parse_clause_str(". a = b"), &registry);
        ctx.assume_clause_props(
            &parse_clause_str(". forAll: x is \\real\n  where: x > 0\n  then: x + a > 0"),
            &registry,
        );
        assert!(ctx.prove_proposition(
            &parse_clause_str(". forAll: y is \\real\n  where: y > 0\n  then: y + b > 0"),
            &registry,
        ));
        assert!(!ctx.prove_proposition(
            &parse_clause_str(". forAll: y is \\real\n  where: y > 0\n  then: y + c > 0"),
            &registry,
        ));

        // Symmetry of !=, double negation, De Morgan, Modus Ponens, Modus Tollens, Iff, AnyOf, OneOf.
        let mut ctx2 = TypeContext::default();
        ctx2.assume_clause_props(&parse_clause_str(". not: x = 0"), &registry);
        assert!(ctx2.prove_proposition(&parse_clause_str(". x != 0"), &registry));
        assert!(ctx2.prove_proposition(&parse_clause_str(". 0 != x"), &registry));

        ctx2.assume_clause_props(
            &parse_clause_str(". if: x != 0\n  then: y > 0"),
            &registry,
        );
        assert!(ctx2.prove_proposition(&parse_clause_str(". y > 0"), &registry));

        // Modus Tollens: if: z = 1 / then: w = 2, and w != 2 => z != 1.
        ctx2.assume_clause_props(
            &parse_clause_str(". if: z = 1\n  then: w = 2"),
            &registry,
        );
        ctx2.assume_clause_props(&parse_clause_str(". w != 2"), &registry);
        assert!(ctx2.prove_proposition(&parse_clause_str(". z != 1"), &registry));

        // Disjunctive elimination on anyOf:
        ctx2.assume_clause_props(
            &parse_clause_str(". anyOf:\n  . z = 1\n  . k = 5"),
            &registry,
        );
        assert!(ctx2.prove_proposition(&parse_clause_str(". k = 5"), &registry));

        // Exclusive disjunction on oneOf:
        ctx2.assume_clause_props(
            &parse_clause_str(". oneOf:\n  . k = 5\n  . m = 9"),
            &registry,
        );
        assert!(ctx2.prove_proposition(&parse_clause_str(". m != 9"), &registry));

        // Biconditional (`have: ... / iff: ...`)
        ctx2.assume_clause_props(
            &parse_clause_str(". have: k = 5\n  iff: p = q"),
            &registry,
        );
        assert!(ctx2.prove_proposition(&parse_clause_str(". p = q"), &registry));
        assert!(ctx2.prove_proposition(&parse_clause_str(". f(p) = f(q)"), &registry));

        // De Morgan on negated anyOf:
        ctx2.assume_negated_clauses(
            &[parse_clause_str(". anyOf:\n  . u = 0\n  . v = 0")],
            &registry,
        );
        assert!(ctx2.prove_proposition(&parse_clause_str(". u != 0"), &registry));
        assert!(ctx2.prove_proposition(&parse_clause_str(". v != 0"), &registry));
    }
}
