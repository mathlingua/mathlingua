use rustc_hash::FxHashMap;
use std::collections::{HashMap, HashSet, VecDeque};

use super::*;

pub(super) type TermId = usize;

/// Structured term node for Equality with Uninterpreted Functions (EUF)
/// congruence closure.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Term {
    /// Atomic identifier, literal, or zero-argument constant.
    Atom(String),
    /// Structured application (`$call` for ordinary function calls so both
    /// `a = b => f(a) = f(b)` and `f = g => f(x) = g(x)` follow uniformly,
    /// command/operator applications, member access, indexing, tuples, views).
    App { head: String, args: Vec<TermId> },
    /// Alpha-normalized opaque term (e.g. set builders, mapping literals, or
    /// complex constructs that do not decompose into fixed-arity applications).
    Opaque(String),
}

#[derive(Clone, Debug)]
struct EufNode {
    parent: TermId,
    term: Term,
    key: String,
    use_list: Vec<TermId>,
}

/// Pure-Rust EUF congruence-closure store.
///
/// Empty by default (zero allocations when a scope has no equalities) so
/// cloning `TypeContext` across nested branches stays fast.
#[derive(Clone, Debug, Default)]
pub(super) struct EufStore {
    nodes: Vec<EufNode>,
    intern_map: FxHashMap<Term, TermId>,
    key_to_id: FxHashMap<String, TermId>,
    sig_table: FxHashMap<(String, Vec<TermId>), TermId>,
    merge_count: u64,
}

impl EufStore {
    pub(super) fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub(super) fn has_merges(&self) -> bool {
        self.merge_count > 0
    }

    pub(super) fn merge_count(&self) -> u64 {
        self.merge_count
    }

    pub(super) fn find_const(&self, mut id: TermId) -> TermId {
        while id < self.nodes.len() && self.nodes[id].parent != id {
            id = self.nodes[id].parent;
        }
        id
    }

    fn find(&mut self, id: TermId) -> TermId {
        let root = self.find_const(id);
        let mut cur = id;
        while cur < self.nodes.len() && self.nodes[cur].parent != root {
            let next = self.nodes[cur].parent;
            self.nodes[cur].parent = root;
            cur = next;
        }
        root
    }

    fn intern_node(&mut self, term: Term, key: String) -> TermId {
        if let Some(&existing) = self.intern_map.get(&term) {
            self.key_to_id.entry(key).or_insert(existing);
            return existing;
        }

        let id = self.nodes.len();
        let app_info = match &term {
            Term::App { head, args } => Some((head.clone(), args.clone())),
            _ => None,
        };

        self.nodes.push(EufNode {
            parent: id,
            term: term.clone(),
            key: key.clone(),
            use_list: Vec::new(),
        });
        self.intern_map.insert(term, id);
        self.key_to_id.entry(key).or_insert(id);

        if let Some((head, args)) = app_info {
            let mut norm_args = Vec::with_capacity(args.len());
            for &arg in &args {
                let root = self.find(arg);
                norm_args.push(root);
                if !self.nodes[root].use_list.contains(&id) {
                    self.nodes[root].use_list.push(id);
                }
            }
            let sig = (head, norm_args);
            if let Some(&other) = self.sig_table.get(&sig) {
                if self.find(other) != self.find(id) {
                    self.merge(id, other);
                }
            } else {
                self.sig_table.insert(sig, id);
            }
        }

        id
    }

    /// Interns a Mathlingua expression AST into the EUF term graph.
    pub(super) fn intern_expression(&mut self, expression: &Expression) -> TermId {
        let expr = unwrap_expr(expression);
        let key = canonical_expression_key(expr);
        if let Some(&existing) = self.key_to_id.get(&key) {
            return existing;
        }

        match &expr.kind {
            ExpressionKind::Name(name) | ExpressionKind::InferredName(name) => {
                self.intern_node(Term::Atom(name.clone()), key)
            }
            ExpressionKind::Operator(op) => self.intern_node(Term::Atom(op.text.clone()), key),
            ExpressionKind::FunctionCall { name, arguments } => {
                let fn_id = self.intern_node(Term::Atom(name.clone()), name.clone());
                let mut args = Vec::with_capacity(arguments.len() + 1);
                args.push(fn_id);
                for arg in arguments {
                    args.push(self.intern_expression(arg));
                }
                self.intern_node(
                    Term::App {
                        head: "$call".to_owned(),
                        args,
                    },
                    key,
                )
            }
            ExpressionKind::Command(command) => {
                let shape = shape_for_command_expression(command);
                let arg_exprs = command_expression_arguments(command);
                if arg_exprs.is_empty() && command.context.is_none() {
                    self.intern_node(Term::Atom(shape.signature), key)
                } else if command.context.is_some() {
                    self.intern_node(Term::Opaque(key.clone()), key)
                } else {
                    let args = arg_exprs
                        .into_iter()
                        .map(|arg| self.intern_expression(arg))
                        .collect();
                    self.intern_node(
                        Term::App {
                            head: shape.signature,
                            args,
                        },
                        key,
                    )
                }
            }
            ExpressionKind::InfixCommand {
                left,
                command,
                right,
            } => {
                let shape = shape_for_infix_command(command);
                let mut args = Vec::new();
                args.push(self.intern_expression(left));
                for mid in infix_command_arguments(command) {
                    args.push(self.intern_expression(mid));
                }
                args.push(self.intern_expression(right));
                self.intern_node(
                    Term::App {
                        head: shape.signature,
                        args,
                    },
                    key,
                )
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let l = self.intern_expression(left);
                let r = self.intern_expression(right);
                self.intern_node(
                    Term::App {
                        head: format!("$bin:{}", binary_operator_symbol(operator)),
                        args: vec![l, r],
                    },
                    key,
                )
            }
            ExpressionKind::Prefix {
                operator,
                expression,
            } => {
                let inner = self.intern_expression(expression);
                self.intern_node(
                    Term::App {
                        head: format!("$un:{}", unary_operator_symbol(operator)),
                        args: vec![inner],
                    },
                    key,
                )
            }
            ExpressionKind::Postfix {
                expression,
                operator,
            } => {
                let inner = self.intern_expression(expression);
                self.intern_node(
                    Term::App {
                        head: format!("$post:{}", operator.text),
                        args: vec![inner],
                    },
                    key,
                )
            }
            ExpressionKind::MemberAccess { owner, name } => {
                let o = self.intern_expression(owner);
                self.intern_node(
                    Term::App {
                        head: format!("$mem:{name}"),
                        args: vec![o],
                    },
                    key,
                )
            }
            ExpressionKind::MemberCall {
                owner,
                name,
                arguments,
            } => {
                let mut args = Vec::with_capacity(arguments.len() + 1);
                args.push(self.intern_expression(owner));
                for arg in arguments {
                    args.push(self.intern_expression(arg));
                }
                self.intern_node(
                    Term::App {
                        head: format!("$memcall:{name}"),
                        args,
                    },
                    key,
                )
            }
            ExpressionKind::IndexedCall(call) => {
                let mut args = Vec::with_capacity(call.indices.len() + 1);
                args.push(self.intern_node(Term::Atom(call.target.clone()), call.target.clone()));
                for idx in &call.indices {
                    args.push(self.intern_expression(idx));
                }
                self.intern_node(
                    Term::App {
                        head: "$idx".to_owned(),
                        args,
                    },
                    key,
                )
            }
            ExpressionKind::SubsetCall(call) => match call {
                SubsetCall::One { target, first, .. } => {
                    let t = self.intern_node(Term::Atom(target.clone()), target.clone());
                    let a = self.intern_node(Term::Atom(first.clone()), first.clone());
                    self.intern_node(
                        Term::App {
                            head: "$idx".to_owned(),
                            args: vec![t, a],
                        },
                        key,
                    )
                }
                SubsetCall::Two {
                    target,
                    first,
                    second,
                    ..
                } => {
                    let t = self.intern_node(Term::Atom(target.clone()), target.clone());
                    let a = self.intern_node(Term::Atom(first.clone()), first.clone());
                    let b = self.intern_node(Term::Atom(second.clone()), second.clone());
                    self.intern_node(
                        Term::App {
                            head: "$idx".to_owned(),
                            args: vec![t, a, b],
                        },
                        key,
                    )
                }
                SubsetCall::Nested { .. } => self.intern_node(Term::Opaque(key.clone()), key),
            },
            ExpressionKind::Tuple(elements) => {
                if elements
                    .iter()
                    .all(|e| matches!(e, TupleExpressionElement::Expression(_)))
                {
                    let args = elements
                        .iter()
                        .filter_map(|e| match e {
                            TupleExpressionElement::Expression(inner) => {
                                Some(self.intern_expression(inner))
                            }
                            _ => None,
                        })
                        .collect();
                    self.intern_node(
                        Term::App {
                            head: "$tuple".to_owned(),
                            args,
                        },
                        key,
                    )
                } else {
                    self.intern_node(Term::Opaque(key.clone()), key)
                }
            }
            ExpressionKind::ViewAs {
                expression,
                target,
                through,
            } => {
                let mut args = vec![self.intern_expression(expression)];
                let target_tag = target
                    .as_ref()
                    .map(|ty| {
                        key_for_type_expression(ty)
                            .map(|(k, _)| k)
                            .unwrap_or_else(|| key_for_non_command_type_expression(ty))
                    })
                    .unwrap_or_default();
                let through_tag = through
                    .as_ref()
                    .map(|cmd| {
                        for arg in command_expression_arguments(cmd) {
                            args.push(self.intern_expression(arg));
                        }
                        shape_for_command_expression(cmd).signature
                    })
                    .unwrap_or_default();
                self.intern_node(
                    Term::App {
                        head: format!("$view:{target_tag}:{through_tag}"),
                        args,
                    },
                    key,
                )
            }
            ExpressionKind::Coercion { ty, value } => {
                let val_id = self.intern_expression(value);
                let ty_key = key_for_type_expression(ty)
                    .map(|(k, _)| k)
                    .unwrap_or_else(|| key_for_non_command_type_expression(ty));
                self.intern_node(
                    Term::App {
                        head: format!("$coerce:{ty_key}"),
                        args: vec![val_id],
                    },
                    key,
                )
            }
            ExpressionKind::Set(_) | ExpressionKind::Mapping { .. } => {
                let alpha = alpha_normalize_expression_key(expr);
                self.intern_node(Term::Opaque(alpha), key)
            }
            _ => self.intern_node(Term::Opaque(key.clone()), key),
        }
    }

    /// Interns a normalized key string into the EUF term graph.
    pub(super) fn intern_key(&mut self, key: &str) -> TermId {
        let trimmed = key.trim();
        if let Some(&existing) = self.key_to_id.get(trimmed) {
            return existing;
        }
        if is_simple_atomic_key(trimmed) {
            return self.intern_node(Term::Atom(trimmed.to_owned()), trimmed.to_owned());
        }
        if let Ok(parsed) = crate::frontend::formulation::parse_expression(trimmed) {
            let id = self.intern_expression(&parsed);
            self.key_to_id.entry(trimmed.to_owned()).or_insert(id);
            return id;
        }
        self.intern_node(Term::Opaque(trimmed.to_owned()), trimmed.to_owned())
    }

    /// Merges two term equivalence classes and propagates congruence closure.
    pub(super) fn merge(&mut self, a: TermId, b: TermId) -> bool {
        let mut worklist = VecDeque::new();
        worklist.push_back((a, b));
        let mut changed = false;
        let mut steps = 0usize;

        while let Some((left, right)) = worklist.pop_front() {
            steps += 1;
            if steps > 1024 {
                break;
            }
            let r1 = self.find(left);
            let r2 = self.find(right);
            if r1 == r2 {
                continue;
            }
            changed = true;
            self.merge_count = self.merge_count.wrapping_add(1);

            // Choose canonical root deterministically: prefer shorter key, then lexicographical.
            let (winner, loser) = if (self.nodes[r1].key.len(), &self.nodes[r1].key)
                <= (self.nodes[r2].key.len(), &self.nodes[r2].key)
            {
                (r1, r2)
            } else {
                (r2, r1)
            };

            self.nodes[loser].parent = winner;
            let moved_uses = std::mem::take(&mut self.nodes[loser].use_list);
            for parent_id in moved_uses {
                if !self.nodes[winner].use_list.contains(&parent_id) {
                    self.nodes[winner].use_list.push(parent_id);
                }
            }

            let uses = self.nodes[winner].use_list.clone();
            for parent_id in uses {
                let Some((head, raw_args)) = (match &self.nodes[parent_id].term {
                    Term::App { head, args } => Some((head.clone(), args.clone())),
                    _ => None,
                }) else {
                    continue;
                };
                let norm_args: Vec<TermId> = raw_args.into_iter().map(|id| self.find(id)).collect();
                let sig = (head, norm_args);
                if let Some(&existing) = self.sig_table.get(&sig) {
                    let e_root = self.find(existing);
                    let p_root = self.find(parent_id);
                    if e_root != p_root {
                        worklist.push_back((e_root, p_root));
                    }
                } else {
                    self.sig_table.insert(sig, parent_id);
                }
            }
        }

        changed
    }

    pub(super) fn merge_keys(&mut self, left: &str, right: &str) -> bool {
        let left = left.trim();
        let right = right.trim();
        if left.is_empty() || right.is_empty() || left == right {
            return false;
        }
        let a = self.intern_key(left);
        let b = self.intern_key(right);
        self.merge(a, b)
    }

    /// Evaluates an expression to its existing EUF equivalence-class root
    /// without mutating `self` (supports congruence lookup in `sig_table`).
    fn lookup_expression_root(&self, expression: &Expression) -> Option<TermId> {
        let expr = unwrap_expr(expression);
        let key = canonical_expression_key(expr);
        if let Some(&id) = self.key_to_id.get(&key) {
            return Some(self.find_const(id));
        }

        match &expr.kind {
            ExpressionKind::Name(name) | ExpressionKind::InferredName(name) => {
                self.key_to_id.get(name).map(|&id| self.find_const(id))
            }
            ExpressionKind::FunctionCall { name, arguments } => {
                let fn_root = self.key_to_id.get(name).map(|&id| self.find_const(id))?;
                let mut arg_roots = Vec::with_capacity(arguments.len() + 1);
                arg_roots.push(fn_root);
                for arg in arguments {
                    arg_roots.push(self.lookup_expression_root(arg)?);
                }
                self.sig_table
                    .get(&("$call".to_owned(), arg_roots))
                    .map(|&id| self.find_const(id))
            }
            ExpressionKind::Command(command) => {
                let shape = shape_for_command_expression(command);
                let arg_exprs = command_expression_arguments(command);
                if arg_exprs.is_empty() && command.context.is_none() {
                    return self
                        .key_to_id
                        .get(&shape.signature)
                        .map(|&id| self.find_const(id));
                }
                if command.context.is_some() {
                    return None;
                }
                let arg_roots = arg_exprs
                    .into_iter()
                    .map(|arg| self.lookup_expression_root(arg))
                    .collect::<Option<Vec<_>>>()?;
                self.sig_table
                    .get(&(shape.signature, arg_roots))
                    .map(|&id| self.find_const(id))
            }
            ExpressionKind::InfixCommand {
                left,
                command,
                right,
            } => {
                let shape = shape_for_infix_command(command);
                let mut arg_roots = vec![self.lookup_expression_root(left)?];
                for mid in infix_command_arguments(command) {
                    arg_roots.push(self.lookup_expression_root(mid)?);
                }
                arg_roots.push(self.lookup_expression_root(right)?);
                self.sig_table
                    .get(&(shape.signature, arg_roots))
                    .map(|&id| self.find_const(id))
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let l = self.lookup_expression_root(left)?;
                let r = self.lookup_expression_root(right)?;
                self.sig_table
                    .get(&(
                        format!("$bin:{}", binary_operator_symbol(operator)),
                        vec![l, r],
                    ))
                    .map(|&id| self.find_const(id))
            }
            ExpressionKind::Prefix {
                operator,
                expression,
            } => {
                let inner = self.lookup_expression_root(expression)?;
                self.sig_table
                    .get(&(
                        format!("$un:{}", unary_operator_symbol(operator)),
                        vec![inner],
                    ))
                    .map(|&id| self.find_const(id))
            }
            ExpressionKind::Postfix {
                expression,
                operator,
            } => {
                let inner = self.lookup_expression_root(expression)?;
                self.sig_table
                    .get(&(format!("$post:{}", operator.text), vec![inner]))
                    .map(|&id| self.find_const(id))
            }
            ExpressionKind::MemberAccess { owner, name } => {
                let o = self.lookup_expression_root(owner)?;
                self.sig_table
                    .get(&(format!("$mem:{name}"), vec![o]))
                    .map(|&id| self.find_const(id))
            }
            ExpressionKind::MemberCall {
                owner,
                name,
                arguments,
            } => {
                let mut arg_roots = vec![self.lookup_expression_root(owner)?];
                for arg in arguments {
                    arg_roots.push(self.lookup_expression_root(arg)?);
                }
                self.sig_table
                    .get(&(format!("$memcall:{name}"), arg_roots))
                    .map(|&id| self.find_const(id))
            }
            ExpressionKind::IndexedCall(call) => {
                let t = self
                    .key_to_id
                    .get(&call.target)
                    .map(|&id| self.find_const(id))?;
                let mut arg_roots = vec![t];
                for idx in &call.indices {
                    arg_roots.push(self.lookup_expression_root(idx)?);
                }
                self.sig_table
                    .get(&("$idx".to_owned(), arg_roots))
                    .map(|&id| self.find_const(id))
            }
            ExpressionKind::SubsetCall(call) => match call {
                SubsetCall::One { target, first, .. } => {
                    let t = self.key_to_id.get(target).map(|&id| self.find_const(id))?;
                    let a = self.key_to_id.get(first).map(|&id| self.find_const(id))?;
                    self.sig_table
                        .get(&("$idx".to_owned(), vec![t, a]))
                        .map(|&id| self.find_const(id))
                }
                SubsetCall::Two {
                    target,
                    first,
                    second,
                    ..
                } => {
                    let t = self.key_to_id.get(target).map(|&id| self.find_const(id))?;
                    let a = self.key_to_id.get(first).map(|&id| self.find_const(id))?;
                    let b = self.key_to_id.get(second).map(|&id| self.find_const(id))?;
                    self.sig_table
                        .get(&("$idx".to_owned(), vec![t, a, b]))
                        .map(|&id| self.find_const(id))
                }
                SubsetCall::Nested { .. } => None,
            },
            ExpressionKind::Tuple(elements) => {
                let mut arg_roots = Vec::with_capacity(elements.len());
                for elem in elements {
                    let TupleExpressionElement::Expression(inner) = elem else {
                        return None;
                    };
                    arg_roots.push(self.lookup_expression_root(inner)?);
                }
                self.sig_table
                    .get(&("$tuple".to_owned(), arg_roots))
                    .map(|&id| self.find_const(id))
            }
            ExpressionKind::ViewAs {
                expression,
                target,
                through,
            } => {
                let mut arg_roots = vec![self.lookup_expression_root(expression)?];
                let target_tag = target
                    .as_ref()
                    .map(|ty| {
                        key_for_type_expression(ty)
                            .map(|(k, _)| k)
                            .unwrap_or_else(|| key_for_non_command_type_expression(ty))
                    })
                    .unwrap_or_default();
                let through_tag = match through {
                    Some(cmd) => {
                        for arg in command_expression_arguments(cmd) {
                            arg_roots.push(self.lookup_expression_root(arg)?);
                        }
                        shape_for_command_expression(cmd).signature
                    }
                    None => String::new(),
                };
                self.sig_table
                    .get(&(format!("$view:{target_tag}:{through_tag}"), arg_roots))
                    .map(|&id| self.find_const(id))
            }
            ExpressionKind::Set(_) | ExpressionKind::Mapping { .. } => {
                let alpha = alpha_normalize_expression_key(expr);
                self.intern_map
                    .get(&Term::Opaque(alpha))
                    .map(|&id| self.find_const(id))
            }
            _ => None,
        }
    }

    fn lookup_key_root(&self, key: &str) -> Option<TermId> {
        let trimmed = key.trim();
        if let Some(&id) = self.key_to_id.get(trimmed) {
            return Some(self.find_const(id));
        }
        if is_simple_atomic_key(trimmed) {
            return None;
        }
        let parsed = crate::frontend::formulation::parse_expression(trimmed).ok()?;
        self.lookup_expression_root(&parsed)
    }

    /// Returns the canonical representative key for `key`'s equivalence class
    /// if `key` is interned in this EUF store.
    pub(super) fn canonical_representative_key(&self, key: &str) -> Option<String> {
        if !self.has_merges() {
            return None;
        }
        let root = self.lookup_key_root(key)?;
        self.nodes.get(root).map(|n| n.key.clone())
    }

    /// Returns all currently interned keys in this EUF store.
    pub(super) fn all_keys(&self) -> Vec<String> {
        self.key_to_id.keys().cloned().collect()
    }

    /// Returns true if two expressions are provably equal under EUF congruence
    /// closure and alpha-equivalence of bound variables.
    pub(super) fn are_equal_expressions(&self, left: &Expression, right: &Expression) -> bool {
        let l = unwrap_expr(left);
        let r = unwrap_expr(right);
        let lk = canonical_expression_key(l);
        let rk = canonical_expression_key(r);
        if lk == rk {
            return true;
        }
        if let (Some(r1), Some(r2)) = (
            self.lookup_expression_root(l),
            self.lookup_expression_root(r),
        ) && r1 == r2
        {
            return true;
        }
        if alpha_normalize_expression_key(l) == alpha_normalize_expression_key(r) {
            return true;
        }

        // Structural congruence recursion: handles fresh compound expressions
        // like `f(a) = f(b)` or `f(x) = g(x)` even when neither side was
        // previously interned in the store.
        match (&l.kind, &r.kind) {
            (
                ExpressionKind::FunctionCall {
                    name: n1,
                    arguments: a1,
                },
                ExpressionKind::FunctionCall {
                    name: n2,
                    arguments: a2,
                },
            ) => {
                a1.len() == a2.len()
                    && self.are_equal_keys(n1, n2)
                    && a1
                        .iter()
                        .zip(a2)
                        .all(|(x, y)| self.are_equal_expressions(x, y))
            }
            (ExpressionKind::Command(c1), ExpressionKind::Command(c2)) => {
                let s1 = shape_for_command_expression(c1);
                let s2 = shape_for_command_expression(c2);
                let a1 = command_expression_arguments(c1);
                let a2 = command_expression_arguments(c2);
                s1.signature == s2.signature
                    && c1.context == c2.context
                    && a1.len() == a2.len()
                    && a1
                        .into_iter()
                        .zip(a2)
                        .all(|(x, y)| self.are_equal_expressions(x, y))
            }
            (
                ExpressionKind::InfixCommand {
                    left: l1,
                    command: c1,
                    right: r1,
                },
                ExpressionKind::InfixCommand {
                    left: l2,
                    command: c2,
                    right: r2,
                },
            ) => {
                let s1 = shape_for_infix_command(c1);
                let s2 = shape_for_infix_command(c2);
                let m1 = infix_command_arguments(c1);
                let m2 = infix_command_arguments(c2);
                s1.signature == s2.signature
                    && m1.len() == m2.len()
                    && self.are_equal_expressions(l1, l2)
                    && self.are_equal_expressions(r1, r2)
                    && m1
                        .into_iter()
                        .zip(m2)
                        .all(|(x, y)| self.are_equal_expressions(x, y))
            }
            (
                ExpressionKind::Binary {
                    left: l1,
                    operator: o1,
                    right: r1,
                },
                ExpressionKind::Binary {
                    left: l2,
                    operator: o2,
                    right: r2,
                },
            ) => {
                binary_operator_symbol(o1) == binary_operator_symbol(o2)
                    && self.are_equal_expressions(l1, l2)
                    && self.are_equal_expressions(r1, r2)
            }
            (
                ExpressionKind::Prefix {
                    operator: o1,
                    expression: e1,
                },
                ExpressionKind::Prefix {
                    operator: o2,
                    expression: e2,
                },
            ) => {
                unary_operator_symbol(o1) == unary_operator_symbol(o2)
                    && self.are_equal_expressions(e1, e2)
            }
            (
                ExpressionKind::Postfix {
                    expression: e1,
                    operator: o1,
                },
                ExpressionKind::Postfix {
                    expression: e2,
                    operator: o2,
                },
            ) => o1.text == o2.text && self.are_equal_expressions(e1, e2),
            (
                ExpressionKind::MemberAccess {
                    owner: o1,
                    name: n1,
                },
                ExpressionKind::MemberAccess {
                    owner: o2,
                    name: n2,
                },
            ) => n1 == n2 && self.are_equal_expressions(o1, o2),
            (
                ExpressionKind::MemberCall {
                    owner: o1,
                    name: n1,
                    arguments: a1,
                },
                ExpressionKind::MemberCall {
                    owner: o2,
                    name: n2,
                    arguments: a2,
                },
            ) => {
                n1 == n2
                    && a1.len() == a2.len()
                    && self.are_equal_expressions(o1, o2)
                    && a1
                        .iter()
                        .zip(a2)
                        .all(|(x, y)| self.are_equal_expressions(x, y))
            }
            (ExpressionKind::IndexedCall(c1), ExpressionKind::IndexedCall(c2)) => {
                c1.indices.len() == c2.indices.len()
                    && self.are_equal_keys(&c1.target, &c2.target)
                    && c1
                        .indices
                        .iter()
                        .zip(&c2.indices)
                        .all(|(x, y)| self.are_equal_expressions(x, y))
            }
            (ExpressionKind::SubsetCall(s1), ExpressionKind::SubsetCall(s2)) => match (s1, s2) {
                (
                    SubsetCall::One {
                        target: t1,
                        first: f1,
                        ..
                    },
                    SubsetCall::One {
                        target: t2,
                        first: f2,
                        ..
                    },
                ) => self.are_equal_keys(t1, t2) && self.are_equal_keys(f1, f2),
                (
                    SubsetCall::Two {
                        target: t1,
                        first: f1,
                        second: sc1,
                        ..
                    },
                    SubsetCall::Two {
                        target: t2,
                        first: f2,
                        second: sc2,
                        ..
                    },
                ) => {
                    self.are_equal_keys(t1, t2)
                        && self.are_equal_keys(f1, f2)
                        && self.are_equal_keys(sc1, sc2)
                }
                _ => s1 == s2,
            },
            (ExpressionKind::Tuple(e1), ExpressionKind::Tuple(e2)) => {
                e1.len() == e2.len()
                    && e1.iter().zip(e2).all(|(x, y)| match (x, y) {
                        (
                            TupleExpressionElement::Expression(ex),
                            TupleExpressionElement::Expression(ey),
                        ) => self.are_equal_expressions(ex, ey),
                        _ => x == y,
                    })
            }
            (
                ExpressionKind::ViewAs {
                    expression: e1,
                    target: t1,
                    through: th1,
                },
                ExpressionKind::ViewAs {
                    expression: e2,
                    target: t2,
                    through: th2,
                },
            ) => {
                let target_eq = match (t1, t2) {
                    (None, None) => true,
                    (Some(a), Some(b)) => {
                        let ka = key_for_type_expression(a)
                            .map(|(k, _)| k)
                            .unwrap_or_else(|| key_for_non_command_type_expression(a));
                        let kb = key_for_type_expression(b)
                            .map(|(k, _)| k)
                            .unwrap_or_else(|| key_for_non_command_type_expression(b));
                        self.are_equal_keys(&ka, &kb)
                    }
                    _ => false,
                };
                let through_eq = match (th1, th2) {
                    (None, None) => true,
                    (Some(c1), Some(c2)) => {
                        let s1 = shape_for_command_expression(c1);
                        let s2 = shape_for_command_expression(c2);
                        let a1 = command_expression_arguments(c1);
                        let a2 = command_expression_arguments(c2);
                        s1.signature == s2.signature
                            && a1.len() == a2.len()
                            && a1
                                .into_iter()
                                .zip(a2)
                                .all(|(x, y)| self.are_equal_expressions(x, y))
                    }
                    _ => false,
                };
                target_eq && through_eq && self.are_equal_expressions(e1, e2)
            }
            _ => false,
        }
    }

    /// Returns true if two normalized key strings are equal under EUF congruence
    /// closure (including refined type keys with `::`).
    pub(super) fn are_equal_keys(&self, left: &str, right: &str) -> bool {
        let l = left.trim();
        let r = right.trim();
        if l == r {
            return true;
        }
        let l_id = self.key_to_id.get(l).copied();
        let r_id = self.key_to_id.get(r).copied();
        if let (Some(a), Some(b)) = (l_id, r_id)
            && self.find_const(a) == self.find_const(b)
        {
            return true;
        }
        let l_atomic = is_simple_atomic_key(l);
        let r_atomic = is_simple_atomic_key(r);
        if l_atomic && r_atomic {
            // Both sides are simple atomic keys whose `key_to_id` equivalence
            // was already checked above; parsing cannot discover any other link.
            return false;
        }
        if l_atomic && l_id.is_none() && !r.starts_with('(') && !r.contains("[:") {
            return false;
        }
        if r_atomic && r_id.is_none() && !l.starts_with('(') && !l.contains("[:") {
            return false;
        }
        if !self.has_merges()
            && !l.starts_with('{')
            && !r.starts_with('{')
            && !l.contains("{{")
            && !r.contains("{{")
            && !l.contains('|')
            && !r.contains('|')
            && !l.contains("=>")
            && !r.contains("=>")
            && !l.contains('(')
            && !r.contains('(')
            && !l.contains("[:")
            && !r.contains("[:")
            && !l.contains(' ')
            && !r.contains(' ')
        {
            return false;
        }
        if let (Some((lp, lb)), Some((rp, rb))) = (l.split_once("::"), r.split_once("::")) {
            if lp == rp {
                let lb_cmd = format!("\\{lb}");
                let rb_cmd = format!("\\{rb}");
                return self.are_equal_keys(&lb_cmd, &rb_cmd);
            }
            return false;
        }
        if let (Ok(e1), Ok(e2)) = (
            crate::frontend::formulation::parse_expression(l),
            crate::frontend::formulation::parse_expression(r),
        ) {
            return self.are_equal_expressions(&e1, &e2);
        }
        false
    }

    /// Returns all known key strings in `key`'s EUF equivalence class (always
    /// including `key` itself).
    pub(super) fn equivalent_keys(&self, key: &str) -> Vec<String> {
        let trimmed = key.trim();
        if !self.has_merges() {
            return vec![trimmed.to_owned()];
        }
        let Some(root) = self.lookup_key_root(trimmed) else {
            return vec![trimmed.to_owned()];
        };
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        if seen.insert(trimmed.to_owned()) {
            result.push(trimmed.to_owned());
        }
        for (id, node) in self.nodes.iter().enumerate() {
            if self.find_const(id) == root && seen.insert(node.key.clone()) {
                result.push(node.key.clone());
            }
        }
        for (k, &id) in &self.key_to_id {
            if self.find_const(id) == root && seen.insert(k.clone()) {
                result.push(k.clone());
            }
        }
        result
    }
}

pub(super) fn unwrap_expr(expression: &Expression) -> &Expression {
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. } | ExpressionKind::Labeled { expression, .. } => {
            unwrap_expr(expression)
        }
        _ => expression,
    }
}

fn is_simple_atomic_key(key: &str) -> bool {
    if key.is_empty() {
        return true;
    }
    if let Some(rest) = key.strip_prefix('\\') {
        return !rest.is_empty()
            && !rest.starts_with('\\')
            && !rest.starts_with('.')
            && !rest.starts_with(':')
            && rest
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.');
    }
    key.chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '\'')
}

pub(super) fn canonical_expression_key(expression: &Expression) -> String {
    key_for_expression(unwrap_expr(expression))
}

pub(super) fn binary_operator_symbol(operator: &BinaryOperator) -> String {
    match operator {
        BinaryOperator::Equality(op)
        | BinaryOperator::Special(op)
        | BinaryOperator::Add(op)
        | BinaryOperator::Subtract(op)
        | BinaryOperator::Multiply(op)
        | BinaryOperator::Divide(op)
        | BinaryOperator::Power(op) => op.text.clone(),
        BinaryOperator::Named(op) => op.name.clone(),
    }
}

pub(super) fn unary_operator_symbol(operator: &UnaryOperator) -> String {
    match operator {
        UnaryOperator::Arithmetic(op) | UnaryOperator::Named(op) => op.text.clone(),
    }
}

/// Alpha-normalizes bound variable names inside set builders and mapping
/// literals so `{x_ : x_ "in" A | x_ > 0}` and `{y_ : y_ "in" A | y_ > 0}` (and
/// `(x_) => x_ + 1` and `(y_) => y_ + 1`) produce identical canonical keys.
pub(super) fn alpha_normalize_expression_key(expression: &Expression) -> String {
    let mut counter = 0usize;
    let normalized = alpha_normalize_expression(expression, &HashMap::new(), &mut counter);
    key_for_expression(&normalized)
}

pub(super) fn alpha_normalize_expression(
    expression: &Expression,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> Expression {
    let kind = match &expression.kind {
        ExpressionKind::Name(name) => ExpressionKind::Name(lookup_alpha_name(name, renaming)),
        ExpressionKind::InferredName(name) => {
            ExpressionKind::InferredName(lookup_alpha_name(name, renaming))
        }
        ExpressionKind::Grouped {
            expression: inner, ..
        }
        | ExpressionKind::Labeled {
            expression: inner, ..
        } => {
            return alpha_normalize_expression(inner, renaming, counter);
        }
        ExpressionKind::FunctionCall { name, arguments } => ExpressionKind::FunctionCall {
            name: lookup_alpha_name(name, renaming),
            arguments: arguments
                .iter()
                .map(|a| alpha_normalize_expression(a, renaming, counter))
                .collect(),
        },
        ExpressionKind::Command(cmd) => {
            ExpressionKind::Command(alpha_normalize_command(cmd, renaming, counter))
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => ExpressionKind::InfixCommand {
            left: Box::new(alpha_normalize_expression(left, renaming, counter)),
            command: alpha_normalize_infix_command(command, renaming, counter),
            right: Box::new(alpha_normalize_expression(right, renaming, counter)),
        },
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => ExpressionKind::Binary {
            left: Box::new(alpha_normalize_expression(left, renaming, counter)),
            operator: operator.clone(),
            right: Box::new(alpha_normalize_expression(right, renaming, counter)),
        },
        ExpressionKind::Prefix {
            operator,
            expression: inner,
        } => ExpressionKind::Prefix {
            operator: operator.clone(),
            expression: Box::new(alpha_normalize_expression(inner, renaming, counter)),
        },
        ExpressionKind::Postfix {
            expression: inner,
            operator,
        } => ExpressionKind::Postfix {
            expression: Box::new(alpha_normalize_expression(inner, renaming, counter)),
            operator: operator.clone(),
        },
        ExpressionKind::MemberAccess { owner, name } => ExpressionKind::MemberAccess {
            owner: Box::new(alpha_normalize_expression(owner, renaming, counter)),
            name: name.clone(),
        },
        ExpressionKind::MemberCall {
            owner,
            name,
            arguments,
        } => ExpressionKind::MemberCall {
            owner: Box::new(alpha_normalize_expression(owner, renaming, counter)),
            name: name.clone(),
            arguments: arguments
                .iter()
                .map(|a| alpha_normalize_expression(a, renaming, counter))
                .collect(),
        },
        ExpressionKind::IndexedCall(call) => ExpressionKind::IndexedCall(IndexedCall {
            span: call.span,
            target: lookup_alpha_name(&call.target, renaming),
            indices: call
                .indices
                .iter()
                .map(|i| alpha_normalize_expression(i, renaming, counter))
                .collect(),
        }),
        ExpressionKind::SubsetCall(call) => ExpressionKind::SubsetCall(match call {
            SubsetCall::One {
                span,
                target,
                first,
            } => SubsetCall::One {
                span: *span,
                target: lookup_alpha_name(target, renaming),
                first: lookup_alpha_name(first, renaming),
            },
            SubsetCall::Two {
                span,
                target,
                first,
                second,
            } => SubsetCall::Two {
                span: *span,
                target: lookup_alpha_name(target, renaming),
                first: lookup_alpha_name(first, renaming),
                second: lookup_alpha_name(second, renaming),
            },
            other => other.clone(),
        }),
        ExpressionKind::Tuple(elements) => ExpressionKind::Tuple(
            elements
                .iter()
                .map(|elem| match elem {
                    TupleExpressionElement::Expression(inner) => TupleExpressionElement::Expression(
                        alpha_normalize_expression(inner, renaming, counter),
                    ),
                    other => other.clone(),
                })
                .collect(),
        ),
        ExpressionKind::Set(set) => {
            let mut inner_map = renaming.clone();
            let mut bound = Vec::new();
            collect_set_target_binders(&set.target, &mut bound);
            for name in bound {
                let slot = format!("mlg__p{}", *counter);
                *counter += 1;
                insert_alpha_binding(&mut inner_map, &name, &slot);
            }
            let target = alpha_normalize_set_target(&set.target, &inner_map, counter);
            let specs = set
                .specs
                .iter()
                .map(|s| alpha_normalize_expression(s, &inner_map, counter))
                .collect();
            let predicate = set.predicate.as_ref().map(|p| match p {
                SetPredicate::Expression(inner) => SetPredicate::Expression(Box::new(
                    alpha_normalize_expression(inner, &inner_map, counter),
                )),
                SetPredicate::Definition {
                    span,
                    target,
                    value,
                } => SetPredicate::Definition {
                    span: *span,
                    target: alpha_normalize_set_target(target, &inner_map, counter),
                    value: Box::new(alpha_normalize_expression(value, &inner_map, counter)),
                },
            });
            ExpressionKind::Set(SetExpression {
                span: set.span,
                target,
                specs,
                predicate,
            })
        }
        ExpressionKind::Mapping { lhs, rhs } => {
            let mut inner_map = renaming.clone();
            let mut bound = Vec::new();
            collect_mapping_lhs_binders(lhs, &mut bound);
            for name in bound {
                let slot = format!("mlg__p{}", *counter);
                *counter += 1;
                insert_alpha_binding(&mut inner_map, &name, &slot);
            }
            let new_lhs = Box::new(alpha_normalize_expression(lhs, &inner_map, counter));
            let new_rhs = Box::new(alpha_normalize_expression(rhs, &inner_map, counter));
            ExpressionKind::Mapping {
                lhs: new_lhs,
                rhs: new_rhs,
            }
        }
        ExpressionKind::Coercion { ty, value } => ExpressionKind::Coercion {
            ty: alpha_normalize_type_expression(ty, renaming, counter),
            value: Box::new(alpha_normalize_expression(value, renaming, counter)),
        },
        ExpressionKind::ViewAs {
            expression: inner,
            target,
            through,
        } => ExpressionKind::ViewAs {
            expression: Box::new(alpha_normalize_expression(inner, renaming, counter)),
            target: target
                .as_ref()
                .map(|t| alpha_normalize_type_expression(t, renaming, counter)),
            through: through
                .as_ref()
                .map(|c| alpha_normalize_command(c, renaming, counter)),
        },
        ExpressionKind::IsType { subject, ty } => ExpressionKind::IsType {
            subject: Box::new(alpha_normalize_expression(subject, renaming, counter)),
            ty: alpha_normalize_type_expression(ty, renaming, counter),
        },
        ExpressionKind::IsPredicate { subjects, ty } => ExpressionKind::IsPredicate {
            subjects: subjects
                .iter()
                .map(|s| alpha_normalize_expression(s, renaming, counter))
                .collect(),
            ty: alpha_normalize_type_expression(ty, renaming, counter),
        },
        ExpressionKind::IsNotPredicate { subjects, ty } => ExpressionKind::IsNotPredicate {
            subjects: subjects
                .iter()
                .map(|s| alpha_normalize_expression(s, renaming, counter))
                .collect(),
            ty: alpha_normalize_type_expression(ty, renaming, counter),
        },
        ExpressionKind::SpecStatement(stmt) => ExpressionKind::SpecStatement(SpecStatement {
            span: stmt.span,
            subject: Box::new(alpha_normalize_expression(&stmt.subject, renaming, counter)),
            operator: stmt.operator.clone(),
            name: lookup_alpha_name(&stmt.name, renaming),
        }),
        ExpressionKind::SpecStatementExpr {
            subject,
            operator,
            target,
        } => ExpressionKind::SpecStatementExpr {
            subject: Box::new(alpha_normalize_expression(subject, renaming, counter)),
            operator: operator.clone(),
            target: Box::new(alpha_normalize_expression(target, renaming, counter)),
        },
        ExpressionKind::SpecPredicate {
            subjects,
            operator,
            target,
        } => ExpressionKind::SpecPredicate {
            subjects: subjects
                .iter()
                .map(|s| alpha_normalize_expression(s, renaming, counter))
                .collect(),
            operator: operator.clone(),
            target: Box::new(alpha_normalize_expression(target, renaming, counter)),
        },
        ExpressionKind::InfixSpecStatement {
            subjects,
            spec,
            right,
        } => ExpressionKind::InfixSpecStatement {
            subjects: subjects
                .iter()
                .map(|s| alpha_normalize_expression(s, renaming, counter))
                .collect(),
            spec: alpha_normalize_infix_spec(spec, renaming, counter),
            right: Box::new(alpha_normalize_expression(right, renaming, counter)),
        },
        ExpressionKind::MemberOf {
            subject,
            collection,
        } => ExpressionKind::MemberOf {
            subject: Box::new(alpha_normalize_expression(subject, renaming, counter)),
            collection: Box::new(alpha_normalize_expression(collection, renaming, counter)),
        },
        ExpressionKind::FreshFor { symbol, target } => ExpressionKind::FreshFor {
            symbol: Box::new(alpha_normalize_expression(symbol, renaming, counter)),
            target: Box::new(alpha_normalize_expression(target, renaming, counter)),
        },
        other => other.clone(),
    };
    Expression::new(expression.span, kind)
}

pub(super) fn insert_alpha_binding(map: &mut HashMap<String, String>, name: &str, slot: &str) {
    let base = name.trim_end_matches('_');
    map.insert(name.to_owned(), slot.to_owned());
    if !base.is_empty() {
        map.insert(base.to_owned(), slot.to_owned());
        map.insert(format!("{base}_"), slot.to_owned());
        map.insert(format!("{base}__"), slot.to_owned());
    }
}

pub(super) fn lookup_alpha_name(name: &str, renaming: &HashMap<String, String>) -> String {
    if let Some(mapped) = renaming.get(name) {
        return mapped.clone();
    }
    let base = name.trim_end_matches('_');
    if let Some(mapped) = renaming.get(base) {
        return mapped.clone();
    }
    name.to_owned()
}

fn collect_set_target_binders(target: &SetTarget, out: &mut Vec<String>) {
    match &target.kind {
        SetTargetKind::Name(n) => {
            if !out.contains(n) {
                out.push(n.clone());
            }
        }
        SetTargetKind::PlaceholderForm(form) => collect_placeholder_form_binders(form, out),
        SetTargetKind::Expression { placeholders, .. } => {
            for p in placeholders {
                if !out.contains(p) {
                    out.push(p.clone());
                }
            }
        }
        SetTargetKind::Alias { name, target } | SetTargetKind::Introduction { name, target } => {
            if !out.contains(name) {
                out.push(name.clone());
            }
            collect_set_target_binders(target, out);
        }
        SetTargetKind::Function { name, arguments } => {
            if !out.contains(name) {
                out.push(name.clone());
            }
            for arg in arguments {
                collect_set_target_binders(arg, out);
            }
        }
        SetTargetKind::Tuple(elements) => {
            for elem in elements {
                if let SetTargetElement::Target(t) = elem {
                    collect_set_target_binders(t, out);
                }
            }
        }
    }
}

fn collect_placeholder_form_binders(form: &PlaceholderForm, out: &mut Vec<String>) {
    match &form.kind {
        PlaceholderFormKind::Placeholder(p) => {
            if !out.contains(&p.name) {
                out.push(p.name.clone());
            }
        }
        PlaceholderFormKind::Variadic(v) => {
            if !out.contains(&v.name) {
                out.push(v.name.clone());
            }
        }
        PlaceholderFormKind::Function {
            placeholder,
            arguments,
        } => {
            if !out.contains(&placeholder.name) {
                out.push(placeholder.name.clone());
            }
            for arg in arguments {
                if !out.contains(&arg.name) {
                    out.push(arg.name.clone());
                }
            }
        }
    }
}

fn collect_mapping_lhs_binders(lhs: &Expression, out: &mut Vec<String>) {
    match &unwrap_expr(lhs).kind {
        ExpressionKind::Name(n) => {
            if !out.contains(n) {
                out.push(n.clone());
            }
        }
        ExpressionKind::Tuple(elems) => {
            for elem in elems {
                if let TupleExpressionElement::Expression(inner) = elem {
                    collect_mapping_lhs_binders(inner, out);
                }
            }
        }
        ExpressionKind::IsType { subject, .. } => collect_mapping_lhs_binders(subject, out),
        ExpressionKind::IsPredicate { subjects, .. }
        | ExpressionKind::SpecPredicate { subjects, .. }
        | ExpressionKind::InfixSpecStatement { subjects, .. } => {
            for s in subjects {
                collect_mapping_lhs_binders(s, out);
            }
        }
        ExpressionKind::SpecStatement(stmt) => collect_mapping_lhs_binders(&stmt.subject, out),
        ExpressionKind::SpecStatementExpr { subject, .. }
        | ExpressionKind::MemberOf { subject, .. } => collect_mapping_lhs_binders(subject, out),
        _ => {}
    }
}

fn alpha_normalize_set_target(
    target: &SetTarget,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> SetTarget {
    let kind = match &target.kind {
        SetTargetKind::Name(n) => SetTargetKind::Name(lookup_alpha_name(n, renaming)),
        SetTargetKind::PlaceholderForm(form) => {
            SetTargetKind::PlaceholderForm(alpha_normalize_placeholder_form(form, renaming))
        }
        SetTargetKind::Expression {
            expression,
            placeholders,
        } => SetTargetKind::Expression {
            expression: Box::new(alpha_normalize_expression(expression, renaming, counter)),
            placeholders: placeholders
                .iter()
                .map(|p| lookup_alpha_name(p, renaming))
                .collect(),
        },
        SetTargetKind::Alias { name, target } => SetTargetKind::Alias {
            name: lookup_alpha_name(name, renaming),
            target: Box::new(alpha_normalize_set_target(target, renaming, counter)),
        },
        SetTargetKind::Introduction { name, target } => SetTargetKind::Introduction {
            name: lookup_alpha_name(name, renaming),
            target: Box::new(alpha_normalize_set_target(target, renaming, counter)),
        },
        SetTargetKind::Function { name, arguments } => SetTargetKind::Function {
            name: lookup_alpha_name(name, renaming),
            arguments: arguments
                .iter()
                .map(|a| alpha_normalize_set_target(a, renaming, counter))
                .collect(),
        },
        SetTargetKind::Tuple(elements) => SetTargetKind::Tuple(
            elements
                .iter()
                .map(|elem| match elem {
                    SetTargetElement::Target(t) => {
                        SetTargetElement::Target(alpha_normalize_set_target(t, renaming, counter))
                    }
                    SetTargetElement::Operator(op) => SetTargetElement::Operator(op.clone()),
                })
                .collect(),
        ),
    };
    SetTarget {
        span: target.span,
        kind,
    }
}

fn alpha_normalize_placeholder_form(
    form: &PlaceholderForm,
    renaming: &HashMap<String, String>,
) -> PlaceholderForm {
    let kind = match &form.kind {
        PlaceholderFormKind::Placeholder(p) => PlaceholderFormKind::Placeholder(Placeholder {
            span: p.span,
            name: lookup_alpha_name(&p.name, renaming),
        }),
        PlaceholderFormKind::Variadic(v) => {
            let mut next = v.clone();
            next.name = lookup_alpha_name(&v.name, renaming);
            PlaceholderFormKind::Variadic(next)
        }
        PlaceholderFormKind::Function {
            placeholder,
            arguments,
        } => PlaceholderFormKind::Function {
            placeholder: Placeholder {
                span: placeholder.span,
                name: lookup_alpha_name(&placeholder.name, renaming),
            },
            arguments: arguments
                .iter()
                .map(|a| Placeholder {
                    span: a.span,
                    name: lookup_alpha_name(&a.name, renaming),
                })
                .collect(),
        },
    };
    PlaceholderForm {
        span: form.span,
        kind,
    }
}

fn alpha_normalize_command(
    command: &CommandExpression,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> CommandExpression {
    CommandExpression {
        span: command.span,
        chain: command.chain.clone(),
        head_args: command
            .head_args
            .iter()
            .map(|g| CurlyExpressionArgs {
                span: g.span,
                expressions: g
                    .expressions
                    .iter()
                    .map(|e| alpha_normalize_expression(e, renaming, counter))
                    .collect(),
                rows: g.rows.clone(),
            })
            .collect(),
        tail: command
            .tail
            .iter()
            .map(|t| CommandExpressionTailPart {
                span: t.span,
                optional: t.optional,
                chain: t.chain.clone(),
                args: t
                    .args
                    .iter()
                    .map(|g| CurlyExpressionArgs {
                        span: g.span,
                        expressions: g
                            .expressions
                            .iter()
                            .map(|e| alpha_normalize_expression(e, renaming, counter))
                            .collect(),
                        rows: g.rows.clone(),
                    })
                    .collect(),
            })
            .collect(),
        paren_args: command
            .paren_args
            .iter()
            .map(|g| ParenExpressionArgs {
                span: g.span,
                expressions: g
                    .expressions
                    .iter()
                    .map(|e| alpha_normalize_expression(e, renaming, counter))
                    .collect(),
            })
            .collect(),
        context: command.context.clone(),
    }
}

fn alpha_normalize_infix_command(
    command: &InfixCommand,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> InfixCommand {
    InfixCommand {
        span: command.span,
        chain: command.chain.clone(),
        head_args: command
            .head_args
            .iter()
            .map(|g| CurlyExpressionArgs {
                span: g.span,
                expressions: g
                    .expressions
                    .iter()
                    .map(|e| alpha_normalize_expression(e, renaming, counter))
                    .collect(),
                rows: g.rows.clone(),
            })
            .collect(),
        tail: command
            .tail
            .iter()
            .map(|t| CommandExpressionTailPart {
                span: t.span,
                optional: t.optional,
                chain: t.chain.clone(),
                args: t
                    .args
                    .iter()
                    .map(|g| CurlyExpressionArgs {
                        span: g.span,
                        expressions: g
                            .expressions
                            .iter()
                            .map(|e| alpha_normalize_expression(e, renaming, counter))
                            .collect(),
                        rows: g.rows.clone(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn alpha_normalize_infix_spec(
    spec: &InfixSpec,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> InfixSpec {
    InfixSpec {
        span: spec.span,
        refinement: spec.refinement.clone(),
        chain: spec.chain.clone(),
        head_args: spec
            .head_args
            .iter()
            .map(|g| CurlyExpressionArgs {
                span: g.span,
                expressions: g
                    .expressions
                    .iter()
                    .map(|e| alpha_normalize_expression(e, renaming, counter))
                    .collect(),
                rows: g.rows.clone(),
            })
            .collect(),
        tail: spec
            .tail
            .iter()
            .map(|t| CommandExpressionTailPart {
                span: t.span,
                optional: t.optional,
                chain: t.chain.clone(),
                args: t
                    .args
                    .iter()
                    .map(|g| CurlyExpressionArgs {
                        span: g.span,
                        expressions: g
                            .expressions
                            .iter()
                            .map(|e| alpha_normalize_expression(e, renaming, counter))
                            .collect(),
                        rows: g.rows.clone(),
                    })
                    .collect(),
            })
            .collect(),
        predicate: spec.predicate,
    }
}

fn alpha_normalize_type_expression(
    ty: &TypeExpression,
    renaming: &HashMap<String, String>,
    counter: &mut usize,
) -> TypeExpression {
    match ty {
        TypeExpression::Command(cmd) => {
            TypeExpression::Command(alpha_normalize_command(cmd, renaming, counter))
        }
        TypeExpression::Parameter { span, name } => TypeExpression::Parameter {
            span: *span,
            name: lookup_alpha_name(name, renaming),
        },
        other => other.clone(),
    }
}
