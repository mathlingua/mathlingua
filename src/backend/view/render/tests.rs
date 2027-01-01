use super::{
    build_render_registry, render_documented_text_latex, render_formulation_latex,
    render_group_heading_latex, render_group_parameter_destructurings,
    render_refines_section_latex,
};
use crate::events::EventLog;
use crate::frontend::{
    ParsedSourceFile, SourceFileViewMetadata, parse_document, top_level_item_ids,
};
use std::path::PathBuf;

fn registry_for(source: &str) -> super::RenderRegistry {
    let mut event_log = EventLog::new();
    let document = parse_document(source, &mut event_log);
    assert!(event_log.events().is_empty());
    build_render_registry(&[ParsedSourceFile {
        path: PathBuf::from("test.mlg"),
        source: source.to_string(),
        document,
        item_ids: top_level_item_ids(source),
        view_metadata: SourceFileViewMetadata::default(),
        proto_groups: None,
    }])
}

/// Renders `argument` through a `written:` template that is exactly the single
/// placeholder `A?`, `A+?`, or `A-?`, so the result is the substituted value alone.
fn rendered_with_modifier(modifier: &str, argument: &str) -> String {
    let registry = registry_for(&format!(
        "[\\f:of{{A}}]\nDeclares: X\nAppendix:\n. written: \"A{modifier}?\"\n"
    ));

    render_formulation_latex(&format!(r#"\f:of{{{argument}}}"#), &registry)
        .expect("expected the formulation to render")
}

fn keep(argument: &str) -> String {
    rendered_with_modifier("", argument)
}

fn ensure(argument: &str) -> String {
    rendered_with_modifier("+", argument)
}

fn strip(argument: &str) -> String {
    rendered_with_modifier("-", argument)
}

// =============================================================================

#[test]
fn renders_command_expressions_from_written_templates() {
    let registry = registry_for(
        r#"[\empty.set]
Defines: X is \set
Appendix:
. written: "\emptyset"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\empty.set"#, &registry),
        Some(r#"\emptyset"#.to_string())
    );
}

#[test]
fn renders_direct_component_access_and_calls_with_a_single_dot() {
    let registry = registry_for(
        r#"[\reals]
Defines: Rb ::= (R, 0, succ(n_))
abstractly:
specifies:
. R is \set
. 0 is \natural
. succ is (_ is \natural) -> (_ is \natural)
Appendix:
. written: "\mathbb{R}"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\reals..0"#, &registry),
        Some(r#"\mathbb{R}.0"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\reals..succ(n)"#, &registry),
        Some(r#"\mathbb{R}.succ(n)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\reals..`*`"#, &registry),
        Some(r#"\mathbb{R}.*"#.to_string())
    );
}

#[test]
fn renders_variadic_command_arguments_in_written_templates() {
    let registry = registry_for(
        r#"[\sequence:of{x...n}]
Declares: S
Appendix:
. written: "x? \; (n?)"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\sequence:of{a, b, c}"#, &registry),
        Some(r#"a, b, c \; (3)"#.to_string())
    );
}

#[test]
fn renders_the_most_specific_mapping_parameter_overload() {
    let registry = registry_for(
        r#"[\integral{f(x_, y_)}:d{f.x_}]
Axiom:
then: P
Appendix:
. called: "first parameter integral"

[\integral{f(x_, y_)}:d{f.y_}]
Axiom:
then: P
Appendix:
. called: "second parameter integral"

[\integral{f(x_[i_:=1...n])}:d{f.x1?_, f.x2?_}]
Axiom:
then: P
Appendix:
. called: "two parameter integral"

[\integral{f(x_[i_:=1...n])}:d{f.x_[i_[j_:=1...m]]}]
Axiom:
then: P
Appendix:
. called: "variadic parameter integral"
"#,
    );

    assert_eq!(
        render_formulation_latex(r"\integral[x_, y_ is \real]{x_^2+y_^2}:d{x_}", &registry,),
        Some(r"\textrm{first parameter integral}".to_owned())
    );
    assert_eq!(
        render_formulation_latex(
            r"\integral[x_, y_, z_ is \real]{x_^2+y_^2+z_^2}:d{x_, y_}",
            &registry,
        ),
        Some(r"\textrm{two parameter integral}".to_owned())
    );
    assert_eq!(
        render_formulation_latex(
            r"\integral[x_, y_, z_ is \real]{x_^2+y_^2+z_^2}:d{x_, y_, z_}",
            &registry,
        ),
        Some(r"\textrm{variadic parameter integral}".to_owned())
    );
}

#[test]
fn mapping_parameter_written_templates_render_the_body_and_selected_parameter() {
    let registry = registry_for(
        r#"[\d{f(x_, y_)}:d{f.x_}]
Defines: g(x_, y_) is \function
Appendix:
. written: "\frac{d}{d x_?} f?"
"#,
    );

    assert_eq!(
        render_formulation_latex(r"\d[x_, y_ is \natural]{x_ + y_}:d{x_}", &registry),
        Some(r"\frac{d}{d x} x + y".to_owned())
    );
}

#[test]
fn renders_variadic_map_and_reduce_builtins() {
    let registry = registry_for("");

    assert_eq!(
        render_formulation_latex(r#"\\map{x[1...i_...n]}:to{x[i_] + 1}"#, &registry),
        Some(r#"x_{1} + 1, x_{2} + 1, \ldots, x_{n} + 1"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(
            r#"\\map{x[1...i_...n], y[1...i_...n]}:to{x[i_] + y[i_] + 1}"#,
            &registry
        ),
        Some(r#"x_{1} + y_{1} + 1, x_{2} + y_{2} + 1, \ldots, x_{n} + y_{n} + 1"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\\leftReduce{`+`}:on{x[1...n]}"#, &registry),
        Some(r#"x_{1} + \ldots + x_{n}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\\rightReduce{`+`}:on{x[1...i_...n]}"#, &registry),
        Some(r#"x_{1} + \ldots + x_{i} + \ldots + x_{n}"#.to_string())
    );
}

#[test]
fn renders_let_builtin() {
    let registry = registry_for("");

    assert_eq!(
        render_formulation_latex(
            r#"\\let{x is \\anything}:where{x = x}:then{x = x}"#,
            &registry
        ),
        Some(
            r#"\textrm{let } x \textrm{ is } \textrm{anything} \textrm{ where } x = x \textrm{ then } x = x"#
                .to_string()
        )
    );
}

#[test]
fn renders_variadic_parameters_and_slices_symbolically() {
    let registry = registry_for(
        r#"[\plain{x...}]
States:
that: x... = x...
Appendix:
. written: "x?"

[\one{x[i_ := 1...n]}]
States:
that: x[1...i_...n] = x[1...i_...n]
Appendix:
. written: "x?"

[\zero{x[i_ := 0...n]}]
States:
that: x[0...i_...n] = x[0...i_...n]
Appendix:
. written: "x?"
"#,
    );

    assert_eq!(
        render_group_heading_latex("States", Some(r#"\plain{x...}"#), None, &registry),
        Some(r#"x_{1}, \ldots, x_{.}"#.to_string())
    );
    assert_eq!(
        render_group_heading_latex("States", Some(r#"\one{x[i_ := 1...n]}"#), None, &registry),
        Some(r#"x_{1}, \ldots, x_{i}, \ldots, x_{n}"#.to_string())
    );
    assert_eq!(
        render_group_heading_latex("States", Some(r#"\zero{x[i_ := 0...n]}"#), None, &registry),
        Some(r#"x_{0}, \ldots, x_{i}, \ldots, x_{n}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("x...", &registry),
        Some(r#"x_{1}, \ldots, x_{.}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("x[1...i_...n]", &registry),
        Some(r#"x_{1}, \ldots, x_{i}, \ldots, x_{n}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("x[0...i_...n]", &registry),
        Some(r#"x_{0}, \ldots, x_{i}, \ldots, x_{n}"#.to_string())
    );
}

#[test]
fn renders_variadic_broadcasts_symbolically() {
    let registry = registry_for("");

    assert_eq!(
        render_formulation_latex("x... = 0", &registry),
        Some(r#"x_{1} = 0, \; \ldots, \; x_{.} = 0"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("x[1...n] = 0", &registry),
        Some(r#"x_{1} = 0, \; \ldots, \; x_{n} = 0"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("x[1...i_...n] != 0", &registry),
        Some(r#"x_{1} \ne 0, \; \ldots, \; x_{i} \ne 0, \; \ldots, \; x_{n} \ne 0"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("x[0...n] := y", &registry),
        Some(r#"x_{0} := y, \; \ldots, \; x_{n} := y"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("x[1...n] = y[1...n]", &registry),
        Some(r#"x_{1} = y_{1}, \; \ldots, \; x_{n} = y_{n}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("x[1...i_...n] = y[1...i_...n]", &registry),
        Some(
            r#"x_{1} = y_{1}, \; \ldots, \; x_{i} = y_{i}, \; \ldots, \; x_{n} = y_{n}"#
                .to_string()
        )
    );
    assert_eq!(
        render_formulation_latex(r#"x[1...n] "in" X"#, &registry),
        Some(r#"x_{1} \in X, \; \ldots, \; x_{n} \in X"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"x[1...n] "in"? X"#, &registry),
        Some(r#"x_{1} \in X, \; \ldots, \; x_{n} \in X"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"x[1...n] is \\anything"#, &registry),
        Some(
            r#"x_{1} \textrm{ is } \textrm{anything}, \; \ldots, \; x_{n} \textrm{ is } \textrm{anything}"#
                .to_string()
        )
    );
    assert_eq!(
        render_formulation_latex(r#"x[1...n] is? \\anything"#, &registry),
        Some(
            r#"x_{1} \textrm{ is } \textrm{anything}, \; \ldots, \; x_{n} \textrm{ is } \textrm{anything}"#
                .to_string()
        )
    );
}

#[test]
fn renders_two_dimensional_variadics_and_matrix_templates() {
    let registry = registry_for(
        r#"[\matrix{x[(i_, j_) := (1,1)...(m,n)]}]
Axiom:
then: P
Appendix:
. written: "\left[ x?{{...,...}\\} \right]"

[\matrix.prefix{x[(i_, j_) := (1,1)...(m,n)]}]
Axiom:
then: P
Appendix:
. written: "x?{R...{...C}}"

[\matrix.postfix{x[(i_, j_) := (1,1)...(m,n)]}]
Axiom:
then: P
Appendix:
. written: "x?{{C...}...R}"

[\matrix.both{x[(i_, j_) := (1,1)...(m,n)]}]
Axiom:
then: P
Appendix:
. written: "x?{L...{...C...}...R}"

[\matrix.bmatrix{x[(i_, j_) := (1,1)...(m,n)]}]
Axiom:
then: P
Appendix:
. written: "\begin{bmatrix} x?{{...&...}...\\} \end{bmatrix}"
"#,
    );

    assert_eq!(
        render_formulation_latex(r"\matrix{a, b, c; x, y, z; q, r, s}", &registry),
        Some(r"\left[ a,b,c\\x,y,z\\q,r,s\\ \right]".to_owned())
    );
    assert_eq!(
        render_group_heading_latex(
            "Axiom",
            Some(r"\matrix.bmatrix{x[(i_, j_) := (1,1)...(m,n)]}"),
            None,
            &registry,
        ),
        Some(
            r"\begin{bmatrix} x_{1,1}&\ldots&x_{1,j}&\ldots&x_{1,n}\\\ldots\\x_{i,1}&\ldots&x_{i,j}&\ldots&x_{i,n}\\\ldots\\x_{m,1}&\ldots&x_{m,j}&\ldots&x_{m,n}\\ \end{bmatrix}"
                .to_owned()
        )
    );
    assert_eq!(
        render_formulation_latex("x[a...i_...b, c...j_...d]", &registry),
        Some(
            r"x_{a,c}, \ldots, x_{a,j}, \ldots, x_{a,d}; \; \ldots; \; x_{i,c}, \ldots, x_{i,j}, \ldots, x_{i,d}; \; \ldots; \; x_{b,c}, \ldots, x_{b,j}, \ldots, x_{b,d}"
                .to_owned()
        )
    );
    assert_eq!(
        render_formulation_latex("x[a...b, c...d] = 1", &registry),
        Some(
            r"x_{a,c} = 1, \; \ldots, \; x_{a,d} = 1; \; \ldots; \; x_{b,c} = 1, \; \ldots, \; x_{b,d} = 1"
                .to_owned()
        )
    );
    assert_eq!(
        render_formulation_latex(r"\matrix.prefix{a, b; x, y}", &registry),
        Some("RaCbCRxCyC".to_owned())
    );
    assert_eq!(
        render_formulation_latex(r"\matrix.postfix{a, b; x, y}", &registry),
        Some("CaCbRCxCyR".to_owned())
    );
    assert_eq!(
        render_formulation_latex(r"\matrix.both{a, b; x, y}", &registry),
        Some("LaCbRLxCyR".to_owned())
    );
}

#[test]
fn renders_variadic_written_and_called_join_notation() {
    let registry = registry_for(
        r#"[\post{x...}]
States:
that: x... = x...
Appendix:
. written: "x?{...A}"

[\pre{x...}]
States:
that: x... = x...
Appendix:
. written: "x?{B...}"

[\between{x...}]
States:
that: x... = x...
Appendix:
. written: "x?{...\text{ and }...}"

[\called{x...}]
States:
that: x... = x...
Appendix:
. called: "all of $x?{...\text{ and }...}$"

[\paren{x...}]
States:
that: x... = x...
Appendix:
. written: "x+?{...C...}"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\post{a, b, c}"#, &registry),
        Some("aAbAcA".to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\pre{a, b, c}"#, &registry),
        Some("BaBbBc".to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\between{a, b, c}"#, &registry),
        Some(r#"a\text{ and }b\text{ and }c"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\called{a, b, c}"#, &registry),
        Some(r#"\textrm{all of }a\text{ and }b\text{ and }c"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\paren{a, b, c}"#, &registry),
        Some(r#"\left(aCbCc\right)"#.to_string())
    );
}

#[test]
fn renders_command_context_assignments_as_visible_given_values() {
    let registry = registry_for(
        r#"[\axiom.of.extension]
Axiom:
then: P
Appendix:
. called: "axiom of extension"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\axiom.of.extension#given{A := X; B := Y}"#, &registry),
        Some(r#"\textrm{axiom of extension} \textrm{ given } X; Y"#.to_string())
    );
}

#[test]
fn renders_command_context_assignments_as_visible_using_values() {
    let registry = registry_for(
        r#"[\ordered.pair]
Declares: p
using: A, B is \set
Appendix:
. called: "ordered pair"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\ordered.pair#using{A := X; B := Y}"#, &registry),
        Some(r#"\textrm{ordered pair} \textrm{ using } X; Y"#.to_string())
    );
}

#[test]
fn renders_callable_owner_capabilities_from_written_templates() {
    let registry = registry_for(
        r#"[\relation:from{A}:to{B}]
Declares: R
when: A, B is \set
Enables:
. capability: R(a_, b_) :-> (a_, b_) "in" R
  written: "a_? \: R \: b_?"
Appendix:
. called: "relation from $A?$ to $B?$"
. written: "R? \subseteq A? \times B?"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"R(a, b)"#, &registry),
        Some(r#"a \: R \: b"#.to_string())
    );
}

#[test]
fn renders_member_capabilities_from_written_templates() {
    let registry = registry_for(
        r#"[\group.element:of{G}]
Declares: x
Enables:
. capability: x.inv :=> \group.inverse:of{x}:in{G}
  written: "x+?^{-1}"
Appendix:
. called: "group element"
"#,
    );

    assert_eq!(
        render_formulation_latex("x.inv", &registry),
        Some(r#"x^{-1}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("(x * y).inv = y.inv * x.inv", &registry),
        Some(r#"\left(x \ast y\right)^{-1} = y^{-1} \ast x^{-1}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("(x.inv).inv = x", &registry),
        Some(r#"\left(x^{-1}\right)^{-1} = x"#.to_string())
    );
}

#[test]
fn renders_documented_text_for_view_details() {
    assert_eq!(
        render_documented_text_latex("called", r#"membership of $x_?$ in $X?$"#),
        Some(r#"\textrm{membership of }x\textrm{ in }X"#.to_string())
    );
    assert_eq!(
        render_documented_text_latex("written", r#"x_? \in X?"#),
        Some(r#"x \in X"#.to_string())
    );
}

#[test]
fn renders_is_statements_from_called_templates() {
    let registry = registry_for(
        r#"[\function:on{A}:to{B}]
Declares: f(x__)
Appendix:
. called: "function on $A?$ to $B?$"
. written: "f? : A? \rightarrow B?"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"g is \function:on{X}:to{Y}"#, &registry),
        Some(r#"g : X \rightarrow Y"#.to_string())
    );
}

#[test]
fn renders_is_predicates_with_called_when_written_contains_subject() {
    let registry = registry_for(
        r#"[\function:on{A}:to{B}]
Declares: f(x__)
Appendix:
. called: "function on $A?$ to $B?$"
. written: "f? : A? \rightarrow B?"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"f is? \function:on{A}:to{B}"#, &registry),
        Some(r#"f \textrm{ is } \textrm{function on }A\textrm{ to }B"#.to_string())
    );
}

#[test]
fn renders_called_templates_as_text_when_called_is_present() {
    let registry = registry_for(
        r#"[\group]
Declares: G ::= (X, *, e)
Appendix:
. called: "group"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\group"#, &registry),
        Some(r#"\textrm{group}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"G is \group"#, &registry),
        Some(r#"G \textrm{ is } \textrm{group}"#.to_string())
    );
}

#[test]
fn renders_comma_separated_is_or_spec_subjects_with_called_commands() {
    let registry = registry_for(
        r#"[\set]
Declares: X
Appendix:
. called: "set"
. written: "\operatorname{Set}"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"A, B is \set"#, &registry),
        Some(r#"A, B \textrm{ is } \operatorname{Set}"#.to_string())
    );
}

#[test]
fn renders_is_via_statements_from_called_templates() {
    let registry = registry_for(
        r#"[\set]
Declares: X
Appendix:
. called: "set"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"G is \set via X"#, &registry),
        Some(r#"G \textrm{ is } \textrm{set} \textrm{ via } X"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"G is \set via (X, Y)"#, &registry),
        Some(r#"G \textrm{ is } \textrm{set} \textrm{ via } \left(X, Y\right)"#.to_string())
    );
}

#[test]
fn renders_builtin_type_expressions_as_plain_text() {
    let registry = registry_for("");

    assert_eq!(
        render_formulation_latex(r#"X is \\statement"#, &registry),
        Some(r#"X \textrm{ is } \textrm{statement}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"X, Y is \\expression"#, &registry),
        Some(r#"X, Y \textrm{ is } \textrm{expression}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"S is \\specification"#, &registry),
        Some(r#"S \textrm{ is } \textrm{specification}"#.to_string())
    );
}

#[test]
fn renders_quoted_operators_as_temporary_latex_commands() {
    let registry = registry_for("");

    assert_eq!(
        render_formulation_latex(r#"x "in" X"#, &registry),
        Some(r#"x \in X"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"a "to" B"#, &registry),
        Some(r#"a \to B"#.to_string())
    );
}

#[test]
fn renders_structural_spec_literal_types() {
    let registry = registry_for(
        r#"[\natural]
Declares: n
Appendix:
. written: "\mathbb{N}"

[\reals]
Declares: x
Appendix:
. written: "\mathbb{R}"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"x is (_ is \natural, _ "in" \reals)"#, &registry),
        Some(
            r#"x \textrm{ is } \left(\cdot \textrm{ is } \mathbb{N}, \cdot \in \mathbb{R}\right)"#
                .to_string()
        )
    );
    assert_eq!(
        render_formulation_latex(r#"S is {_ is \natural : ...}"#, &registry),
        Some(
            r#"S \textrm{ is } \left\{\cdot \textrm{ is } \mathbb{N} \: : \: \ldots\right\}"#
                .to_string()
        )
    );
    assert_eq!(
        render_formulation_latex(
            r#"S is {(_ is \natural, _ "in" \reals) : ...}"#,
            &registry
        ),
        Some(
            r#"S \textrm{ is } \left\{\left(\cdot \textrm{ is } \mathbb{N}, \cdot \in \mathbb{R}\right) \: : \: \ldots\right\}"#
                .to_string()
        )
    );
    assert_eq!(
        render_formulation_latex(
            r#"f is (_ is \natural) -> (_ "in" \reals)"#,
            &registry
        ),
        Some(
            r#"f \textrm{ is } \left(\cdot \textrm{ is } \mathbb{N}\right) \to \left(\cdot \in \mathbb{R}\right)"#
                .to_string()
        )
    );
    assert_eq!(
        render_formulation_latex(
            r#"f is (_ is \natural, _ "in" \reals) -> (_ is \natural)"#,
            &registry
        ),
        Some(
            r#"f \textrm{ is } \left(\cdot \textrm{ is } \mathbb{N}, \cdot \in \mathbb{R}\right) \to \left(\cdot \textrm{ is } \mathbb{N}\right)"#
            .to_string()
        )
    );
    assert_eq!(
        render_formulation_latex(r#"x satisfies (_ is \natural)"#, &registry),
        Some(r#"x \textrm{ satisfies } \left(\cdot \textrm{ is } \mathbb{N}\right)"#.to_string())
    );
}

#[test]
fn uses_written_as_called_form_when_called_is_missing() {
    let registry = registry_for(
        r#"[\empty.set]
Defines: X is \set
Appendix:
. written: "\emptyset"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"X != \empty.set"#, &registry),
        Some(r#"X \ne \emptyset"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"X is \empty.set"#, &registry),
        Some(r#"X \textrm{ is } \emptyset"#.to_string())
    );
    assert_eq!(
        render_group_heading_latex("Defines", Some(r#"\empty.set"#), None, &registry),
        Some(r#"\emptyset"#.to_string())
    );
}

#[test]
fn renders_called_templates_with_math_substitutions() {
    let registry = registry_for(
        r#"[\field:over{V}]
Declares: F
Appendix:
. called: "field over $V?$"
. written: "\mathsf{Field}_{V?}"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"G is \field:over{X}"#, &registry),
        Some(r#"G \textrm{ is } \mathsf{Field}_{X}"#.to_string())
    );
}

#[test]
fn renders_refined_command_types_from_called_templates() {
    let registry = registry_for(
        r#"[\function:on{A}:to{B}]
Declares: f(x__)
Appendix:
. called: "function on $A?$ to $B?$"
  written:
  . "f? \: : \: A? \rightarrow B?"

[\(bounded)::function:on{A}:to{B}]
Refines: f(x__)
Appendix:
. adjective: "bounded"
. written: "\operatorname{Bounded}"

[\(continuous)::function:on{A}:to{B}]
Refines: f(x__)
Appendix:
. adjective: "continuous"
. written: "\operatorname{Continuous}"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"g is \function:on{X}:to{Y}"#, &registry),
        Some(r#"g \: : \: X \rightarrow Y"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(
            r#"g is \(bounded, continuous)::function:on{X}:to{Y}"#,
            &registry
        ),
        Some(
            r#"g \textrm{ is } \left(\textrm{bounded}\textrm{ and }\textrm{continuous}\right)\textrm{ }\textrm{function on }X\textrm{ to }Y"#
                .to_string()
        )
    );
}

#[test]
fn renders_refined_predicates_and_missing_placeholders_without_question_marks() {
    let registry = registry_for(
        r#"[\function:?on{A}:?to{B}]
Declares: f(x__)
Appendix:
. called: "function on $A?$ to $B?$"
. written: "f? \: : \: A? \rightarrow B?"

[\(injective)::function:?on{A}:?to{B}]
Refines: f(x__)
Appendix:
. adjective: "injective"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"f is \function"#, &registry),
        Some(r#"f \: : \: A \rightarrow B"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"f is? \(injective)::function"#, &registry),
        Some(
            r#"f \textrm{ is } \textrm{injective}\textrm{ }\textrm{function on }A\textrm{ to }B"#
                .to_string()
        )
    );
}

#[test]
fn renders_definition_group_headings_from_both_documented_forms() {
    let registry = registry_for(
        r#"[\function:on{A}:to{B}]
Declares: f(x__)
Appendix:
. called: "function on $A?$ to $B?$"
. written: "f? \: : \: A? \rightarrow B?"
"#,
    );

    assert_eq!(
        render_group_heading_latex(
            "Declares",
            Some(r#"\function:on{A}:to{B}"#),
            None,
            &registry
        ),
        Some(r#"\textrm{function on }A\textrm{ to }B\quad\htmlClass{mlg-title-written}{f \: : \: A \rightarrow B}"#.to_string())
    );
}

#[test]
fn definition_group_heading_order_is_called_then_written_however_they_are_listed() {
    let registry = registry_for(
        r#"[\function:on{A}:to{B}]
Declares: f(x__)
Appendix:
. written: "f? \: : \: A? \rightarrow B?"
. called: "function on $A?$ to $B?$"
"#,
    );

    // `written:` is listed first, but a title that shows both forms always reads
    // `<called>: <written>`, exactly as when `called:` is listed first.
    assert_eq!(
        render_group_heading_latex(
            "Declares",
            Some(r#"\function:on{A}:to{B}"#),
            None,
            &registry
        ),
        Some(r#"\textrm{function on }A\textrm{ to }B\quad\htmlClass{mlg-title-written}{f \: : \: A \rightarrow B}"#.to_string())
    );

    // Listing `written:` first still decides which form names the item inline.
    assert_eq!(
        render_formulation_latex(r#"g is \function:on{X}:to{Y}"#, &registry),
        Some(r#"g \: : \: X \rightarrow Y"#.to_string())
    );
}

#[test]
fn destructured_parameters_render_as_base_names_in_titles_with_separate_destructuring_lines() {
    // A definition whose header parameters are destructured (`H ::= (X', *', e')`)
    // keeps the plain names in its card title (`H \leq G`) and surfaces the
    // destructuring as separate lines; an expression use also uses plain names.
    let registry = registry_for(
        r#"[H ::= (X', *', e') \:submagma:/ G ::= (X, *, e)]
Declares: H ::= (X', *', e')
Appendix:
. written: "H? \leq G?"
"#,
    );

    let heading = r#"H ::= (X', *', e') \:submagma:/ G ::= (X, *, e)"#;

    assert_eq!(
        render_group_heading_latex("Declares", Some(heading), None, &registry),
        Some(r#"H \leq G"#.to_string())
    );
    assert_eq!(
        render_group_parameter_destructurings("Declares", Some(heading), &registry),
        vec![
            r#"H ::= \left(X', *', e'\right)"#.to_string(),
            r#"G ::= \left(X, \ast, e\right)"#.to_string(),
        ]
    );
    assert_eq!(
        render_formulation_latex(r#"A \:submagma:/ B"#, &registry),
        Some(r#"A \leq B"#.to_string())
    );
}

#[test]
fn renders_plain_called_placeholders_in_group_headings() {
    let registry = registry_for(
        r#"[A \:subset:/ B]
Declares: A
Appendix:
. called: "A? subset of B?"
"#,
    );

    assert_eq!(
        render_group_heading_latex("Declares", Some(r#"A \:subset:/ B"#), None, &registry),
        Some(r#"A\textrm{ subset of }B"#.to_string())
    );
}

#[test]
fn renders_definition_group_heading_forms_without_capitalizing() {
    let registry = registry_for(
        r#"[\set]
Declares: X
Appendix:
. called: "set"
. written: "\operatorname{Set}"
"#,
    );

    assert_eq!(
        render_group_heading_latex("Declares", Some(r#"\set"#), None, &registry),
        Some(r#"\textrm{set}\quad\htmlClass{mlg-title-written}{\operatorname{Set}}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"X is \set"#, &registry),
        Some(r#"X \textrm{ is } \operatorname{Set}"#.to_string())
    );
}

#[test]
fn renders_refines_group_headings_from_refinement_and_refined_called_text() {
    let registry = registry_for(
        r#"[\function:on{A}:to{B}]
Declares: f(x__)
Appendix:
. called: "function on $A?$ to $B?$"
. written: "f? \: : \: A? \rightarrow B?"

[\(continuous)::function:on{A}:to{B}]
Refines: f
Appendix:
. adjective:
  . "continuous"
  . "unbroken"
. written: "\operatorname{Continuous}"
"#,
    );

    assert_eq!(
        render_group_heading_latex(
            "Refines",
            Some(r#"\(continuous)::function:on{A}:to{B}"#),
            Some(r#"f"#),
            &registry
        ),
        Some(r#"\textrm{continuous}\textrm{ }\textrm{function on }A\textrm{ to }B"#.to_string())
    );
}

#[test]
fn renders_explicit_refined_base_in_refines_specifies() {
    let registry = registry_for(
        r#"[\function:?on{A}:?to{B}]
Declares: f(x__) ::= y_
Appendix:
. called: "function@[A]{ on $A?$}@[B]{ to $B?}$"

[\(injective)::function:?on{A}:?to{B}]
Refines: f
Appendix:
. adjective:
  . "injective"
  . "one-to-one"

[\(surjective)::function:?on{A}:?to{B}]
Refines: f
Appendix:
. adjective:
  . "surjective"
  . "onto"
"#,
    );

    assert_eq!(
        render_formulation_latex(
            r#"f is \(injective, surjective)::function:on{A}:to{B}"#,
            &registry,
        ),
        Some(
            r#"f \textrm{ is } \left(\textrm{injective}\textrm{ and }\textrm{surjective}\right)\textrm{ }\textrm{function}\textrm{ on }A\textrm{ to }B"#
                .to_string()
        )
    );
}

#[test]
fn refines_display_keeps_explicit_types_and_infix_refinements_unchanged() {
    let registry = registry_for(
        r#"[\group]
Declares: G
Appendix:
. called: "group"
"#,
    );

    assert_eq!(
        render_refines_section_latex(
            r#"G ::= (X, *, e) is \group"#,
            r#"\(finite)::group"#,
            &registry,
        ),
        Some(r#"G ::= \left(X, \ast, e\right) \textrm{ is } \textrm{group}"#.to_string())
    );
    assert_eq!(
        render_refines_section_latex("A", r#"A \:(nonempty)::subset:/ B"#, &registry),
        None
    );
}

#[test]
fn refines_display_adds_the_base_type_to_operator_targets() {
    let registry = registry_for(
        r#"[\binary.operation:on{X}]
Declares: x_ * y_
Appendix:
. called: "binary operation on $X?$"
"#,
    );

    assert_eq!(
        render_refines_section_latex(
            "x_ * y_",
            r#"\(commutative)::binary.operation:on{X}"#,
            &registry,
        ),
        Some(r#"x \ast y \textrm{ is } \textrm{binary operation on }X"#.to_string())
    );
}

#[test]
fn renders_refined_spec_infix_headings_and_expressions() {
    let registry = registry_for(
        r#"[A \:subset:/ B]
Declares: A
Appendix:
. called: "$A?$ subset of $B?$"

[A \:(nonempty)::subset:/ B]
Refines: A
Appendix:
. adjective: "nonempty"
. written: "A? \subsetneq B?"
"#,
    );

    assert_eq!(
        render_group_heading_latex(
            "Refines",
            Some(r#"A \:(nonempty)::subset:/ B"#),
            Some("A"),
            &registry,
        ),
        Some(r#"A\textrm{ subset of }B\textrm{ }\left(\textrm{nonempty}\right)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"X' \:(nonempty)::subset:/ X"#, &registry),
        Some(r#"X' \subsetneq X"#.to_string())
    );
}

#[test]
fn renders_implicit_refined_spec_infix_adjectives_after_the_base() {
    let registry = registry_for(
        r#"[\set]
Declares: X
Appendix:
. called: "set"

[\(a)::set]
Refines: X
Appendix:
. adjective: "alpha"

[\(b)::set]
Refines: X
Appendix:
. adjective: "beta"

[\(c)::set]
Refines: X
Appendix:
. adjective: "gamma"

[A \:subset:/ B]
Declares: A
Appendix:
. called: "$A?$ subset of $B?$"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"X is \(a, b, c)::set"#, &registry),
        Some(
            r#"X \textrm{ is } \left(\textrm{alpha}\textrm{, }\textrm{beta}\textrm{, and }\textrm{gamma}\right)\textrm{ }\textrm{set}"#
                .to_string()
        )
    );
    assert_eq!(
        render_formulation_latex(r#"X \:(a, b, c)::subset:/ Y"#, &registry),
        Some(
            r#"X\textrm{ subset of }Y\textrm{ }\left(\textrm{alpha}\textrm{, }\textrm{beta}\textrm{, and }\textrm{gamma}\right)"#
                .to_string()
        )
    );
}

#[test]
fn renders_function_forms_with_placeholder_suffixes_hidden() {
    let registry = registry_for("");

    assert_eq!(
        render_formulation_latex("f(x_)", &registry),
        Some(r#"f(x)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("f(x__)", &registry),
        Some(r#"f(x)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("f(x)", &registry),
        Some(r#"f(x)"#.to_string())
    );
}

#[test]
fn renders_trailing_digits_in_names_as_subscripts() {
    let registry = registry_for("");

    assert_eq!(
        render_formulation_latex("x1", &registry),
        Some(r#"x_1"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("abc123 + y2", &registry),
        Some(r#"abc_{123} + y_2"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("f1(x2_)", &registry),
        Some(r#"f_1(x_2)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("{x1 : y2 | z3}", &registry),
        Some(r#"\left\{ x_1 \: : \: y_2 \: | \: z_3 \right\}"#.to_string())
    );
}

#[test]
fn renders_names_with_collection_writing_aliases() {
    let registry = registry_for(
        r#"Writing:
. "alpha :~> \alpha"
. "beta :~> \beta"
"#,
    );

    assert_eq!(
        render_formulation_latex("alpha", &registry),
        Some(r#"\alpha"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("alpha_1", &registry),
        Some(r#"\alpha_1"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("alpha_beta", &registry),
        Some(r#"\alpha_{\beta}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("alpha123 + beta2", &registry),
        Some(r#"\alpha_{123} + \beta_2"#.to_string())
    );
}

#[test]
fn renders_documented_mapping_writing_templates() {
    let registry = registry_for(
        r#"[\real.sequence]
Declares: X ::= x(i_) ::= y_
Appendix:
. called: "real sequence"
. writing: x(i)
  as: "x?_{i?}"
. writing: x(i_)
  as: "\left\{x?\right\}_{i_?=1}^{\infty}"
"#,
    );

    assert_eq!(
        render_formulation_latex("x(j)", &registry),
        Some(r#"x_{j}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"x(i_) is \real.sequence"#, &registry),
        Some(r#"\left\{x\right\}_{i=1}^{\infty} \textrm{ is } \textrm{real sequence}"#.to_string())
    );
}

#[test]
fn renders_tuple_declarations_with_operator_symbols() {
    let registry = registry_for("");

    assert_eq!(
        render_formulation_latex("G ::= (X, *, e)", &registry),
        Some(r#"G ::= \left(X, \ast, e\right)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("G1 ::= (X1, *_1, e1)", &registry),
        Some(r#"G_1 ::= \left(X_1, \ast_1, e_1\right)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("a1 *_1 b1", &registry),
        Some(r#"a_1 \ast_1 b_1"#.to_string())
    );
}

#[test]
fn renders_dot_delimited_grouped_expressions_without_parentheses() {
    let registry = registry_for("");

    assert_eq!(
        render_formulation_latex("(x + y)", &registry),
        Some(r#"\left(x + y\right)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("(.x + y.)", &registry),
        Some(r#"x + y"#.to_string())
    );
}

#[test]
fn renders_stropped_operators_without_backticks() {
    let registry = registry_for("");

    // A backtick-stropped operator renders as the operator itself, not `` `*` ``.
    assert_eq!(
        render_formulation_latex("`*`", &registry),
        Some("*".to_string())
    );
    assert_eq!(
        render_formulation_latex("`*'`", &registry),
        Some("*'".to_string())
    );
}

#[test]
fn renders_conditional_written_templates_for_optional_infix_tail() {
    let registry = registry_for(
        r#"[A \.intersect:?within{U}./ B]
Declares: I
Appendix:
. called: "intersection"
. written: "A? \cap@[U]{_{U?}} B?"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"X \.intersect./ Y"#, &registry),
        Some(r#"X \cap Y"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"X \.intersect:within{Z}./ Y"#, &registry),
        Some(r#"X \cap_{Z} Y"#.to_string())
    );
}

#[test]
fn renders_written_templates_from_states_command_headings() {
    let registry = registry_for(
        r#"[A \.and./ B]
States:
that:
. allOf:
  . A
  . B
Appendix:
. written: "A? \text{ and } B?"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"(.c "in"? A.) \.and./ (.c "in"? B.)"#, &registry),
        Some(r#"c \in A \text{ and } c \in B"#.to_string())
    );
}

#[test]
fn ensure_paren_modifier_wraps_a_nested_documented_statement() {
    let mut registry = registry_for(
        r#"[\not{P}]
States:
when: P is \\statement
that:
. not: P
Appendix:
. written: "\neg P+?"

[P \.and./ Q]
States:
when: P, Q is \\statement
that:
. allOf:
  . P
  . Q
Appendix:
. written: "P? \text{ and } Q?"
"#,
    );
    registry.link_references = true;

    assert_eq!(
        render_formulation_latex(r#"\not{P}"#, &registry),
        Some(r#"\htmlData{mlg-ref=5c6e6f74}{\neg P}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\not{P \.and./ P}"#, &registry),
        Some(
            r#"\htmlData{mlg-ref=5c6e6f74}{\neg \left(\htmlData{mlg-ref=5c2e616e642e2f}{P \text{ and } P}\right)}"#
                .to_string()
        )
    );
}

#[test]
fn renders_theorem_like_command_headings_from_label_when_documentation_is_missing() {
    let registry = registry_for(
        r#"[\axiom.of.unordered.pair]
Axiom:
then: X is \set

[\twin.prime.conjecture]
Conjecture:
then: X is \set
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\axiom.of.unordered.pair"#, &registry),
        Some(r#"\textrm{Axiom of Unordered Pair}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\twin.prime.conjecture"#, &registry),
        Some(r#"\textrm{Twin Prime Conjecture}"#.to_string())
    );
}

#[test]
fn renders_conditional_templates_with_fallbacks_multiple_vars_and_nesting() {
    let registry = registry_for(
        r#"[\decorate:?with{U}]
Declares: D
Appendix:
. called: "decorated"
. written: "d@[U]{_{U?}}:{_X}"

[\both{x}:?and{y}]
Declares: B
Appendix:
. called: "both"
. written: "@[x, y]{x? + y?}:{missing}"

[\nest{x}:?with{y}]
Declares: N
Appendix:
. called: "nested"
. written: "@[x]{x? + @[y]{y?}:{*}}:{0}"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\decorate"#, &registry),
        Some(r#"d_X"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\decorate:with{Z}"#, &registry),
        Some(r#"d_{Z}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\both{A}"#, &registry),
        Some(r#"missing"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\both{A}:and{B}"#, &registry),
        Some(r#"A + B"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\nest{A}"#, &registry),
        Some(r#"A + *"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\nest{A}:with{B}"#, &registry),
        Some(r#"A + B"#.to_string())
    );
}

#[test]
fn renders_conditionals_in_called_templates() {
    let registry = registry_for(
        r#"[\ambient:?within{U}]
Declares: A
Appendix:
. called: "ambient@[U]{ within $U?$}:{ without ambient}"
. written: "\operatorname{Ambient}@[U]{_{U?}}"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\ambient"#, &registry),
        Some(r#"\operatorname{Ambient}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"A is \ambient"#, &registry),
        Some(r#"A \textrm{ is } \operatorname{Ambient}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"A is \ambient:within{Z}"#, &registry),
        Some(r#"A \textrm{ is } \operatorname{Ambient}_{Z}"#.to_string())
    );
}

#[test]
fn written_that_is_a_whole_unbound_conditional_falls_back_to_called() {
    // The `written:` is a single top-level `@[A, B]{…}` with no fallback: with no
    // `on`/`to` arguments its variables are unbound, so it is treated as missing and
    // rendering falls back to `called:`. With the arguments bound it is used.
    let registry = registry_for(
        r#"[\function:?on{A}:?to{B}]
Declares: f(x__)
Appendix:
. called: "func@[A]{ on $A?$}@[B]{ to $B?$}"
. written: "@[A, B]{f? : A? \rightarrow B?}"
"#,
    );

    // No `A`/`B`: the whole `written:` is missing, so `called:` is used ("func").
    assert_eq!(
        render_formulation_latex(r#"\function"#, &registry),
        Some(r#"\textrm{func}"#.to_string())
    );

    // With both bound the `written:` renders.
    assert_eq!(
        render_formulation_latex(r#"\function:on{X}:to{Y}"#, &registry),
        Some(r#"f : X \rightarrow Y"#.to_string())
    );
}

#[test]
fn renders_set_builder_specs() {
    let registry = registry_for("");

    assert_eq!(
        render_formulation_latex("{x : y | z}", &registry),
        Some(r#"\left\{ x \: : \: y \: | \: z \right\}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"{f_(a_, b_) : x_ "in" X | z}"#, &registry),
        Some(r#"\left\{ f(a, b) \: : \: x \in X \: | \: z \right\}"#.to_string())
    );
}

#[test]
fn renders_soft_build_marker_as_space() {
    let registry = registry_for(
        r#"[\set]
Declares: X
Appendix:
. called: "set"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\set@X"#, &registry),
        Some(r#"\textrm{set}\,X"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\set@{(a_, b_) : a_ "in" A; b_ "in" B}"#, &registry),
        Some(
            r#"\textrm{set}\,\left\{ \left(a, b\right) \: : \: a \in A;\, b \in B \right\}"#
                .to_string()
        )
    );
}

#[test]
fn ensure_paren_modifier_wraps_compound_values_exactly_once() {
    // A compound value gains one pair of parentheses.
    assert_eq!(ensure("1+2"), r#"\left(1 + 2\right)"#);
    // An already-parenthesized value keeps exactly one pair, never two.
    assert_eq!(ensure("(1+2)"), r#"\left(1 + 2\right)"#);
    // Redundant layers collapse to exactly one.
    assert_eq!(ensure("(((1+2)))"), r#"\left(1 + 2\right)"#);
}

#[test]
fn ensure_paren_modifier_leaves_single_names_unwrapped() {
    assert_eq!(ensure("a"), "a");
    // A parenthesized name is reduced to the bare name rather than re-wrapped.
    assert_eq!(ensure("(a)"), "a");
}

#[test]
fn strip_paren_modifier_removes_every_wrapping_layer() {
    assert_eq!(strip("1+2"), "1 + 2");
    assert_eq!(strip("(1+2)"), "1 + 2");
    assert_eq!(strip("(((1+2)))"), "1 + 2");
    assert_eq!(strip("a"), "a");
    assert_eq!(strip("(a)"), "a");
}

#[test]
fn keep_paren_modifier_substitutes_the_value_verbatim() {
    assert_eq!(keep("1+2"), "1 + 2");
    assert_eq!(keep("(1+2)"), r#"\left(1 + 2\right)"#);
    assert_eq!(keep("a"), "a");
    assert_eq!(
        keep("(((1+2)))"),
        r#"\left(\left(\left(1 + 2\right)\right)\right)"#
    );
}

#[test]
fn paren_modifiers_only_act_on_parentheses_that_wrap_the_whole_value() {
    // The leading `(` of `(1+2)+(3+4)` closes before the end, so it does not wrap
    // the expression: stripping must not turn this into `1 + 2\right) + \left(3 + 4`.
    let both = r#"\left(1 + 2\right) + \left(3 + 4\right)"#;

    assert_eq!(keep("(1+2)+(3+4)"), both);
    assert_eq!(strip("(1+2)+(3+4)"), both);
    assert_eq!(ensure("(1+2)+(3+4)"), format!(r#"\left({both}\right)"#));
}

#[test]
fn ensure_paren_modifier_treats_a_function_call_as_a_single_atom() {
    assert_eq!(ensure("f(x)"), "f(x)");
    // A comma-separated tuple is compound, so it keeps its parentheses.
    assert_eq!(ensure("(X, Y)"), r#"\left(X, Y\right)"#);
    assert_eq!(strip("(X, Y)"), "X, Y");
}

#[test]
fn paren_modifiers_render_as_bare_names_without_substitutions() {
    // Card titles and other display renderings have no values to parenthesize, so
    // a modifier shows the same name that `X?` does.
    assert_eq!(
        render_documented_text_latex("written", r#"P-? \iff Q+?"#),
        Some(r#"P \iff Q"#.to_string())
    );
    assert_eq!(
        render_documented_text_latex("called", r#"iff of $P-?$ and $Q+?$"#),
        Some(r#"\textrm{iff of }P\textrm{ and }Q"#.to_string())
    );
}

#[test]
fn a_name_followed_by_plus_or_minus_is_still_ordinary_text() {
    let registry = registry_for(
        r#"[\g:of{A}:and{B}]
Declares: X
Appendix:
. written: "A?-B? \: A?+B?"
"#,
    );

    // `A?-B?` is a placeholder, a literal `-`, and another placeholder: the
    // modifier only applies when the `+`/`-` sits between the name and the `?`.
    assert_eq!(
        render_formulation_latex(r#"\g:of{1+2}:and{y}"#, &registry),
        Some(r#"1 + 2-y \: 1 + 2+y"#.to_string())
    );
}

#[test]
fn a_composed_card_title_does_not_change_how_the_item_is_named_inline() {
    let registry = registry_for(
        r#"[\empty.set]
Declares: X
Appendix:
. called: "empty set"
. written: "\emptyset"
"#,
    );

    // The card title shows both forms.
    assert_eq!(
        render_group_heading_latex("Declares", Some(r#"\empty.set"#), None, &registry),
        Some(r#"\textrm{empty set}\quad\htmlClass{mlg-title-written}{\emptyset}"#.to_string())
    );

    // Inline uses of the item keep naming it with a single form, so a title that
    // shows both must not leak into `is` statements, references, or expressions.
    assert_eq!(
        render_formulation_latex(r#"X is \empty.set"#, &registry),
        Some(r#"X \textrm{ is } \emptyset"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"Y != \empty.set"#, &registry),
        Some(r#"Y \ne \emptyset"#.to_string())
    );
}

#[test]
fn a_written_nested_inside_called_pairs_with_it_in_the_title() {
    let registry = registry_for(
        r#"[\function:on{A}:to{B}]
Declares: f(x__)
Appendix:
. called: "function on $A?$ to $B?$"
  written:
  . "f? \: : \: A? \rightarrow B?"
"#,
    );

    assert_eq!(
        render_group_heading_latex(
            "Declares",
            Some(r#"\function:on{A}:to{B}"#),
            None,
            &registry
        ),
        Some(
            r#"\textrm{function on }A\textrm{ to }B\quad\htmlClass{mlg-title-written}{f \: : \: A \rightarrow B}"#
                .to_string()
        )
    );
}

#[test]
fn written_placeholder_with_underscore_matches_header_parameter() {
    let registry = registry_for(
        r#"
[\set.successor:of{X}]
Defines: Y
Appendix:
. called: "set successor"

[\von.neumann.S(n_)]
Defines: S(n_)
Appendix:
. written: "S(n_?)"
. called: "Von Neumann Successor"
"#,
    );

    assert_eq!(
        render_group_heading_latex(
            "Defines",
            Some(r#"\von.neumann.S(n_)"#),
            None,
            &registry
        ),
        Some(
            r#"\textrm{Von Neumann Successor}\quad\htmlClass{mlg-title-written}{S(n)}"#
                .to_string()
        )
    );

    assert_eq!(
        render_formulation_latex(r#"\von.neumann.S(x)"#, &registry),
        Some(r#"S(x)"#.to_string())
    );

    assert_eq!(
        render_formulation_latex(r#"\von.neumann.S(n)"#, &registry),
        Some(r#"S(n)"#.to_string())
    );

    assert_eq!(
        render_documented_text_latex("written", r#"S(n_?)"#),
        Some(r#"S(n)"#.to_string())
    );
}

#[test]
fn renders_named_function_calls_with_vertical_bar_and_subscripts() {
    let registry = registry_for(
        r#"[\real]
Defines: x is \real
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"f[| x_ := a, y_ := b |]"#, &registry),
        Some(r#"\left. f \right |_{x := a, y := b}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"f[| x_ := 0 |]"#, &registry),
        Some(r#"\left. f \right |_{x := 0}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"f[| value := x, index := n |]"#, &registry),
        Some(r#"\left. f \right |_{value := x, index := n}"#.to_string())
    );
}

#[test]
fn renders_variadic_mapping_declarations_as_separate_arguments() {
    let registry = registry_for(
        r#"Writing:
. "varphi :~> \varphi"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"f(x_...)"#, &registry),
        Some(r#"f(x_{1}, \ldots)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"f(x_[i := 1...n])"#, &registry),
        Some(r#"f(x_{1}, \ldots, x_{n})"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"f(x_[i := 0...n])"#, &registry),
        Some(r#"f(x_{0}, \ldots, x_{n})"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"varphi(x_...) is \\statement"#, &registry),
        Some(r#"\varphi(x_{1}, \ldots) \textrm{ is } \textrm{statement}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"varphi(x_[i := 1...n]) is \\statement"#, &registry),
        Some(r#"\varphi(x_{1}, \ldots, x_{n}) \textrm{ is } \textrm{statement}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"f(x_, y_, z_[i := 1...n])"#, &registry),
        Some(r#"f(x, y, z_{1}, \ldots, z_{n})"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"f(x_, y_, z_...)"#, &registry),
        Some(r#"f(x, y, z_{1}, \ldots)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"x_[i := 1...n] is \set"#, &registry),
        Some(r#"x_{1}, \ldots, x_{n} \textrm{ is } \backslashset"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"x_... is \set"#, &registry),
        Some(r#"x_{1}, \ldots \textrm{ is } \backslashset"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"x_[i := 0...n] is \set"#, &registry),
        Some(r#"x_{0}, \ldots, x_{n} \textrm{ is } \backslashset"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"x_[i := 1...n] "in" A"#, &registry),
        Some(r#"x_{1}, \ldots, x_{n} \in A"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"x_... "in" A"#, &registry),
        Some(r#"x_{1}, \ldots \in A"#.to_string())
    );
}

#[test]
fn renders_symbol_value_and_fresh_for_in_prose_style_with_valid_katex() {
    let registry = registry_for(
        r#"Writing:
. "varphi :~> \varphi"
"#,
    );

    let cases = [
        (r#"s is \\symbol"#, r#"s \textrm{ is } \textrm{symbol}"#),
        (
            r#"P is \\symbolicForm"#,
            r#"P \textrm{ is } \textrm{symbolic form}"#,
        ),
        (r#"\\symbol:for{x}"#, r#"\textrm{symbol for } x"#),
        (r#"xs := \\symbol:for{x}"#, r#"xs := \textrm{symbol for } x"#),
        (r#"\\value:for{xs}"#, r#"\textrm{value for } xs"#),
        (
            r#"\\value:for{\\symbol:for{x}}"#,
            r#"\textrm{value for } \textrm{symbol for } x"#,
        ),
        (
            r#"\\symbolicForm:of{varphi}"#,
            r#"\textrm{symbolic form of } \varphi"#,
        ),
        (
            r#"\\symbolicForm:of{(:my.block:)}"#,
            r#"\textrm{symbolic form of } \textrm{[my.block]}"#,
        ),
        (
            r#"F := \\symbolicForm:of{varphi}"#,
            r#"F := \textrm{symbolic form of } \varphi"#,
        ),
        (
            r#"\\symbol:for{B} freshFor \\symbolicForm:of{varphi}"#,
            r#"\textrm{symbol for } B \textrm{ fresh for } \textrm{symbolic form of } \varphi"#,
        ),
        (r#"x freshFor P"#, r#"x \textrm{ fresh for } P"#),
        (
            r#"\\symbol:for{x} freshFor \\symbolicForm:of{(:my.block:)}"#,
            r#"\textrm{symbol for } x \textrm{ fresh for } \textrm{symbolic form of } \textrm{[my.block]}"#,
        ),
        (
            r#"(. \\symbol:for{x} freshFor \\symbolicForm:of{(:my.block:)} .)"#,
            r#"\textrm{symbol for } x \textrm{ fresh for } \textrm{symbolic form of } \textrm{[my.block]}"#,
        ),
    ];

    for (input, expected) in cases {
        let rendered = render_formulation_latex(input, &registry)
            .unwrap_or_else(|| panic!("expected `{input}` to render"));
        assert_eq!(rendered, expected, "unexpected LaTeX for `{input}`");
        crate::backend::view::latex::validate_latex(&rendered)
            .unwrap_or_else(|error| panic!("KaTeX rejected `{rendered}` for `{input}`: {error}"));
    }
}

#[test]
fn renders_variadic_curly_headers_subjects_and_call_slices_with_valid_katex() {
    let registry = registry_for(
        r#"[\set]
Declares: X
Appendix:
. called: "set"

[\combine{a, x[i_ := 1...n]}]
States:
when:
. a is \set
. x[i_ := 1...n] is \set
that: a = a
Appendix:
. written: "a? ; x?{... + ...}"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"\combine{A, B, C}"#, &registry),
        Some(r#"A ; B + C"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"\combine{A, x[i_ := 1...n]}"#, &registry),
        Some(r#"A ; x_{1}, \ldots, x_{i}, \ldots, x_{n}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"p[2...n]"#, &registry),
        Some(r#"p_{2}, \ldots, p_{n}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"p[k...n]"#, &registry),
        Some(r#"p_{k}, \ldots, p_{n}"#.to_string())
    );

    for input in [
        r#"x[i_ := 1...n] is \set"#,
        r#"x[i := 0...n] is \set"#,
        r#"x... is \set"#,
        r#"x...n is \set"#,
        r#"a, x[i_ := 1...n] is \set"#,
        r#"x[i_ := 1...n] "in" A"#,
        r#"\combine{A, B, C}"#,
        r#"\combine{A, x[i_ := 1...n]}"#,
        r#"\combine{A, x[2...n]}"#,
        r#"\combine{A, x[k...n]}"#,
        r#"\combine{A, x...}"#,
        r#"f(x[i_ := 1...n])"#,
        r#"f(x[2...n])"#,
        r#"f(a, x...)"#,
    ] {
        let rendered = render_formulation_latex(input, &registry)
            .unwrap_or_else(|| panic!("expected `{input}` to render"));
        crate::backend::view::latex::validate_latex(&rendered)
            .unwrap_or_else(|error| panic!("KaTeX rejected `{rendered}` for `{input}`: {error}"));
    }
}

#[test]
fn renders_and_links_inherited_refinement_adjectives_on_subtypes() {
    let registry = registry_for(
        r#"[\set]
Declares: X
Appendix:
. called: "set"

[\(nonempty)::set]
Refines: X
Appendix:
. adjective: "non-empty"

[\(bounded:by{M})::set]
Refines: X
when: M is \set
Appendix:
. adjective: "bounded by $M?$"

[\set.of.sets]
Declares: X is \set
Appendix:
. called: "set of sets"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"Fc is \(nonempty)::set.of.sets"#, &registry),
        Some(r#"Fc \textrm{ is } \textrm{non-empty}\textrm{ }\textrm{set of sets}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"Fc is \(bounded:by{M})::set.of.sets"#, &registry),
        Some(
            r#"Fc \textrm{ is } \textrm{bounded by }M\textrm{ }\textrm{set of sets}"#.to_string()
        )
    );

    let linked_registry = registry.with_link_references(true);
    let linked = render_formulation_latex(r#"Fc is \(nonempty)::set.of.sets"#, &linked_registry)
        .expect("linked rendering");
    let set_of_sets_key = &super::definition_reference_keys_for_heading(Some(r"\set.of.sets"))[0];
    let nonempty_set_key =
        &super::definition_reference_keys_for_heading(Some(r"\(nonempty)::set"))[0];
    assert!(
        linked.contains(&format!("mlg-ref={set_of_sets_key}:{nonempty_set_key}")),
        "expected mlg-ref to link \\set.of.sets and inherited \\nonempty::set, got: {linked}"
    );

    let declaration = crate::frontend::formulation::parse_refined_declaration_statement(
        r#"Fc is \(nonempty)::set.of.sets"#,
    )
    .expect("valid refined declaration");
    let linked_decl = super::statements::render_declaration_statement(&declaration, &linked_registry);
    assert!(
        linked_decl.contains(&format!("mlg-ref={set_of_sets_key}:{nonempty_set_key}")),
        "expected declaration mlg-ref to link \\set.of.sets and inherited \\nonempty::set, got: {linked_decl}"
    );
}

#[test]
fn renders_and_links_equivalent_heading_inherited_from_defines_member() {
    let registry = registry_for(
        r#"[\set]
Declares: X
Appendix:
. called: "set"

[A \.set.intersect./ B]
Defines: C is \set
when: A, B is \set
Appendix:
. written: "A? \cap B?"

[A \.set.intersect2./ B]
Defines: C is \set
when: A, B is \set
Appendix:
. written: "A? \cap B?"

[A \.cap./ B]
Equivalent:
when: A, B is \set
to:
. A \.set.intersect./ B
. A \.set.intersect2./ B

[X \.rcap./ Y]
Equivalent:
when: X, Y is \set
to:
. Y \.set.intersect./ X
. Y \.set.intersect2./ X

[A \.custom.cap./ B]
Equivalent:
when: A, B is \set
to:
. A \.set.intersect./ B
. A \.set.intersect2./ B
Appendix:
. written: "A? \sqcap B?"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"P \.cap./ Q"#, &registry),
        Some(r#"P \cap Q"#.to_string())
    );
    assert_eq!(
        render_group_heading_latex("Equivalent", Some(r#"A \.cap./ B"#), None, &registry),
        Some(r#"A \cap B"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"P \.rcap./ Q"#, &registry),
        Some(r#"Q \cap P"#.to_string())
    );
    assert_eq!(
        render_group_heading_latex("Equivalent", Some(r#"X \.rcap./ Y"#), None, &registry),
        Some(r#"Y \cap X"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"P \.custom.cap./ Q"#, &registry),
        Some(r#"P \sqcap Q"#.to_string())
    );

    let linked_registry = registry.with_link_references(true);
    let linked =
        render_formulation_latex(r#"P \.cap./ Q"#, &linked_registry).expect("linked rendering");
    let cap_key = &super::definition_reference_keys_for_heading(Some(r#"A \.cap./ B"#))[0];
    assert!(
        linked.contains(&format!("mlg-ref={cap_key}")),
        "expected mlg-ref to link \\.cap./, got: {linked}"
    );
}

#[test]
fn renders_indexed_expressions_as_subscripts() {
    let registry = registry_for(
        r#"Writing:
. "alpha :~> \alpha"
. "Fc :~> \mathcal{F}"
"#,
    );

    assert_eq!(
        render_formulation_latex("X[j]", &registry),
        Some("X_j".to_string())
    );
    assert_eq!(
        render_formulation_latex("X[1]", &registry),
        Some("X_1".to_string())
    );
    assert_eq!(
        render_formulation_latex("X[i, j]", &registry),
        Some("X_{i, j}".to_string())
    );
    assert_eq!(
        render_formulation_latex("X[i[j]]", &registry),
        Some("X_{i_j}".to_string())
    );
    assert_eq!(
        render_formulation_latex("X[j + 1]", &registry),
        Some("X_{j + 1}".to_string())
    );
    assert_eq!(
        render_formulation_latex("X[i + 1, j - 1]", &registry),
        Some("X_{i + 1, j - 1}".to_string())
    );
    assert_eq!(
        render_formulation_latex("Fc[alpha]", &registry),
        Some(r#"\mathcal{F}_{\alpha}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex("X1[j]", &registry),
        Some("{X_1}_j".to_string())
    );

    for input in [
        "X[j]",
        "X[1]",
        "X[i, j]",
        "X[i[j]]",
        "X[j + 1]",
        "X[i + 1, j - 1]",
        "Fc[alpha]",
        "X1[j]",
    ] {
        let rendered = render_formulation_latex(input, &registry)
            .unwrap_or_else(|| panic!("expected `{input}` to render"));
        crate::backend::view::latex::validate_latex(&rendered)
            .unwrap_or_else(|error| panic!("KaTeX rejected `{rendered}` for `{input}`: {error}"));
    }
}

#[test]
fn uses_only_first_called_and_written_entries_in_titles_and_expressions() {
    let registry = registry_for(
        r#"[\set]
Declares: X
Appendix:
. called:
  . "set"
  . "collection"

[A \.set.diff./ B]
Defines: C is \set
when: A, B is \set
Appendix:
. called:
  . "set difference of $A?$ and $B?$"
  . "relative complement of $B?$ in $A?$"
. written:
  . "A? \setminus B?"
  . "A? - B?"

[A \.set.symdiff./ B]
Defines: C is \set
when: A, B is \set
Appendix:
. called: "symmetric difference of $A?$ and $B?$"
. called: "disjunctive union of $A?$ and $B?$"
. written: "A? \triangle B?"
. written: "A? \oplus B?"

[A \.set.first.written./ B]
Defines: C is \set
when: A, B is \set
Appendix:
. written: "A? \star B?"
. called: "star of $A?$ and $B?$"
  written: "A? \diamond B?"

[#set.theory]
Topic:
Appendix:
. called:
  . "Set Theory"
  . "Foundations of Sets"
"#,
    );

    assert_eq!(
        render_group_heading_latex("Declares", Some(r"\set"), None, &registry),
        Some(r#"\textrm{set}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"X is \set"#, &registry),
        Some(r#"X \textrm{ is } \textrm{set}"#.to_string())
    );

    assert_eq!(
        render_group_heading_latex("Defines", Some(r#"A \.set.diff./ B"#), None, &registry),
        Some(
            r#"\textrm{set difference of }A\textrm{ and }B\quad\htmlClass{mlg-title-written}{A \setminus B}"#
                .to_string()
        )
    );
    assert_eq!(
        render_formulation_latex(r#"X \.set.diff./ Y"#, &registry),
        Some(r#"X \setminus Y"#.to_string())
    );

    assert_eq!(
        render_group_heading_latex("Defines", Some(r#"A \.set.symdiff./ B"#), None, &registry),
        Some(
            r#"\textrm{symmetric difference of }A\textrm{ and }B\quad\htmlClass{mlg-title-written}{A \triangle B}"#
                .to_string()
        )
    );
    assert_eq!(
        render_formulation_latex(r#"X \.set.symdiff./ Y"#, &registry),
        Some(r#"X \triangle Y"#.to_string())
    );

    assert_eq!(
        render_group_heading_latex(
            "Defines",
            Some(r#"A \.set.first.written./ B"#),
            None,
            &registry
        ),
        Some(
            r#"\textrm{star of }A\textrm{ and }B\quad\htmlClass{mlg-title-written}{A \star B}"#
                .to_string()
        )
    );
    assert_eq!(
        render_formulation_latex(r#"X \.set.first.written./ Y"#, &registry),
        Some(r#"X \star Y"#.to_string())
    );

    assert_eq!(
        super::resolve_topic_heading_latex(Some("#set.theory"), &registry),
        Some(r#"\textrm{Set Theory}"#.to_string())
    );
}

#[test]
fn renders_stage1_extended_predicates_with_valid_katex() {
    let registry = registry_for(
        r#"[\set]
Declares: X
Appendix:
. called: "set"

[A \:subset:/ B]
Declares: A is \set
when: B is? \set
Appendix:
. written: "A? \subseteq B?"
"#,
    );

    assert_eq!(
        render_formulation_latex(r#"A, B is? \set"#, &registry),
        Some(r#"A, B \textrm{ is } \textrm{set}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"a, b "in"? X"#, &registry),
        Some(r#"a, b \in X"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"A, B \:subset?:/ U"#, &registry),
        Some(r#"A, B \subseteq U"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"x is? T"#, &registry),
        Some(r#"x \textrm{ is } T"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"f is? (_ "in" A) -> (_ "in" B)"#, &registry),
        Some(r#"f \textrm{ is } \left(\cdot \in A\right) \to \left(\cdot \in B\right)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"* is? \set"#, &registry),
        Some(r#"\ast \textrm{ is } \textrm{set}"#.to_string())
    );

    for input in [
        r#"A, B is? \set"#,
        r#"a, b "in"? X"#,
        r#"A, B \:subset?:/ U"#,
        r#"x is? T"#,
        r#"f is? (_ "in" A) -> (_ "in" B)"#,
        r#"x[1...n] is? \set"#,
        r#"x[1...n] "in"? X"#,
        r#"x_[i := 1...n] is? \set"#,
        r#"A[..., ...] is? \set"#,
        r#"* is? \set"#,
    ] {
        let rendered = render_formulation_latex(input, &registry)
            .unwrap_or_else(|| panic!("expected LaTeX for `{input}`"));
        crate::backend::view::latex::validate_latex(&rendered)
            .unwrap_or_else(|error| panic!("KaTeX rejected `{rendered}` for `{input}`: {error}"));
    }
}

#[test]
fn renders_views_headings_and_as_through_expressions() {
    let registry = registry_for(
        r#"
[\integer]
Declares: n
Appendix:
. called: "integer"

[\rational]
Declares: r
Appendix:
. called: "rational"

[\integer.as.rational]
Views:
canonically:
from: n is \integer
to: r is \rational
Appendix:
. called: "integer as rational"
. written: "\iota(n?)"

[\identity.view]
Views:
from: n is \integer
to: r is \rational

[\basis.coords:given{B}]
Views:
between: v is \integer
and: w is \rational
Appendix:
. forwardWritten: "[v?]_{B?}"
. reverseWritten: "\Phi_{B?}^{-1}(w?)"
"#,
    );

    // Directed `Views:` with `called:` and `written:`
    assert_eq!(
        render_group_heading_latex("Views", Some(r#"\integer.as.rational"#), None, &registry),
        Some(r#"\textrm{integer as rational}\quad\htmlClass{mlg-title-written}{\iota(n)}"#.to_string())
    );
    // Directed `Views:` omitting `called:` and `written:` shows only identity written form
    assert_eq!(
        render_group_heading_latex("Views", Some(r#"\identity.view"#), None, &registry),
        Some(r#"n"#.to_string())
    );
    // Bidirectional `Views:` omitting `called:` shows only forward/reverse written forms
    assert_eq!(
        render_group_heading_latex("Views", Some(r#"\basis.coords:given{B}"#), None, &registry),
        Some(r#"[v]_{B},\; \Phi_{B}^{-1}(w)"#.to_string())
    );

    // Expression rendering for `as`, `through`, and `as ... through ...`
    assert_eq!(
        render_formulation_latex(r#"k as \rational"#, &registry),
        Some(r#"\iota(k)"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"k through \identity.view"#, &registry),
        Some(r#"k"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(r#"v through \basis.coords:given{E}"#, &registry),
        Some(r#"[v]_{E}"#.to_string())
    );
    assert_eq!(
        render_formulation_latex(
            r#"w as \integer through \basis.coords:given{E}"#,
            &registry
        ),
        Some(r#"\Phi_{E}^{-1}(w)"#.to_string())
    );

    for input in [
        r#"k as \rational"#,
        r#"k through \identity.view"#,
        r#"v through \basis.coords:given{E}"#,
        r#"w as \integer through \basis.coords:given{E}"#,
    ] {
        let rendered = render_formulation_latex(input, &registry)
            .unwrap_or_else(|| panic!("expected LaTeX for `{input}`"));
        crate::backend::view::latex::validate_latex(&rendered)
            .unwrap_or_else(|error| panic!("KaTeX rejected `{rendered}` for `{input}`: {error}"));
    }
}
