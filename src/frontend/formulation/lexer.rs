use logos::{Logos, SpannedIter};
use super::token::{LexicalError, Token};

pub type Spanned<Tok, Loc, Error> = Result<(Loc, Tok, Loc), Error>;

pub struct Lexer<'input> {
    tokens: SpannedIter<'input, Token>,
}

impl<'input> Lexer<'input> {
    pub fn new(input: &'input str) -> Self {
        Self {
            tokens: Token::lexer(input).spanned(),
        }
    }
}

impl<'input> Iterator for Lexer<'input> {
    type Item = Spanned<Token, usize, LexicalError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.tokens
            .next()
            .map(|(token, span)| token.map(|token| (span.start, token, span.end)))
    }
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::Lexer;
    use crate::frontend::formulation::token::{LexicalError, Token};

    #[test]
    fn lexes_placeholders_names_and_operators() {
        let tokens: Vec<_> = Lexer::new("f(_, x_, y__) + |op| neg| |prime")
            .map(|item| item.expect("expected valid token").1)
            .collect();

        assert_eq!(
            tokens,
            vec![
                Token::Name("f".to_string()),
                Token::LParen,
                Token::AnonymousPlaceholder,
                Token::Comma,
                Token::Placeholder("x".to_string()),
                Token::Comma,
                Token::MagneticPlaceholder("y".to_string()),
                Token::RParen,
                Token::Plus,
                Token::NamedOperator("op".to_string()),
                Token::PrefixNamedOperator("neg".to_string()),
                Token::PostfixNamedOperator("prime".to_string()),
            ]
        );
    }

    #[test]
    fn lexes_decimal_numeric_literals_as_single_tokens() {
        let tokens: Vec<_> = Lexer::new("1.2")
            .map(|item| item.expect("expected valid token").1)
            .collect();

        assert_eq!(tokens, vec![Token::Decimal("1.2".to_string())]);
    }

    #[test]
    fn lexes_direct_component_access_without_confusing_it_with_ellipsis() {
        let tokens: Vec<_> = Lexer::new(r"\reals..0 ... X.a")
            .map(|item| item.expect("expected valid token").1)
            .collect();

        assert_eq!(
            tokens,
            vec![
                Token::CommandStart,
                Token::Name("reals".to_string()),
                Token::DirectDot,
                Token::Name("0".to_string()),
                Token::Ellipsis,
                Token::Name("X".to_string()),
                Token::Dot,
                Token::Name("a".to_string()),
            ]
        );
    }

    #[test]
    fn lexes_command_related_tokens() {
        let tokens: Vec<_> = Lexer::new(r#"\function:?on{A}:to{B}(x)"#)
            .map(|item| item.expect("expected valid token").1)
            .collect();

        assert_eq!(
            tokens,
            vec![
                Token::CommandStart,
                Token::Name("function".to_string()),
                Token::OptionalColon,
                Token::Name("on".to_string()),
                Token::LBrace,
                Token::Name("A".to_string()),
                Token::RBrace,
                Token::Colon,
                Token::Name("to".to_string()),
                Token::LBrace,
                Token::Name("B".to_string()),
                Token::RBrace,
                Token::LParen,
                Token::Name("x".to_string()),
                Token::RParen,
            ]
        );
    }

    #[test]
    fn lexes_labels_and_quoted_names() {
        let tokens: Vec<_> = Lexer::new(r#"(x)[:some.label:] "in" X"#)
            .map(|item| item.expect("expected valid token").1)
            .collect();

        assert_eq!(
            tokens,
            vec![
                Token::LParen,
                Token::Name("x".to_string()),
                Token::RParen,
                Token::Label(vec!["some".to_string(), "label".to_string()]),
                Token::QuotedName("in".to_string()),
                Token::Name("X".to_string()),
            ]
        );

        // Multi-labels with commas are not valid labels
        let has_label = Lexer::new(r#"(x)[:l1, l2:]"#)
            .any(|item| matches!(item, Ok((_, Token::Label(_), _))));
        assert!(!has_label);
    }

    #[test]
    fn lexes_alias_tokens_named_argument_delimiters_and_predicates() {
        let tokens: Vec<_> = Lexer::new(
            r#"(.x.) [| |] :|left| |mid| |right|: :|both|: ::= := :=> :-> :<->: :~> => -> |-> is via @ is? is_not? \. ./ \: :/ ?:/"#,
        )
        .map(|item| item.expect("expected valid token").1)
        .collect();

        assert_eq!(
            tokens,
            vec![
                Token::DotLParen,
                Token::Name("x".to_string()),
                Token::DotRParen,
                Token::LNamedArguments,
                Token::RNamedArguments,
                Token::LeftNamedOperator("left".to_string()),
                Token::NamedOperator("mid".to_string()),
                Token::RightNamedOperator("right".to_string()),
                Token::BothNamedOperator("both".to_string()),
                Token::Introduce,
                Token::Declare,
                Token::ExpressionAlias,
                Token::SpecOperatorAlias,
                Token::IffSpecOperatorAlias,
                Token::WritingAlias,
                Token::FunctionArrow,
                Token::TypeArrow,
                Token::SpecialOperator("|->".to_string()),
                Token::Is,
                Token::Via,
                Token::At,
                Token::IsPredicate,
                Token::Name("is_not".to_string()),
                Token::Question,
                Token::InfixCommandStart,
                Token::InfixCommandEnd,
                Token::InfixSpecStart,
                Token::InfixSpecEnd,
                Token::InfixSpecPredicateEnd,
            ]
        );
    }

    #[test]
    fn lexes_stropped_operator_names() {
        let tokens: Vec<_> = Lexer::new(r#"`*` `*+` `+_-*` `*_free`"#)
            .map(|item| item.expect("expected valid token").1)
            .collect();

        assert_eq!(
            tokens,
            vec![
                Token::Name("`*`".to_string()),
                Token::Name("`*+`".to_string()),
                Token::Name("`+_-*`".to_string()),
                Token::Name("`*_free`".to_string()),
            ]
        );
    }

    #[test]
    fn lexes_general_special_operators() {
        let tokens: Vec<_> = Lexer::new(r#"** +_-* *_1 *_free :** **: :**: :*_free"#)
            .map(|item| item.expect("expected valid token").1)
            .collect();

        assert_eq!(
            tokens,
            vec![
                Token::SpecialOperator("**".to_string()),
                Token::SpecialOperator("+_-*".to_string()),
                Token::SpecialOperator("*_1".to_string()),
                Token::SpecialOperator("*_free".to_string()),
                Token::LeftSpecialOperator("**".to_string()),
                Token::RightSpecialOperator("**".to_string()),
                Token::BothSpecialOperator("**".to_string()),
                Token::LeftSpecialOperator("*_free".to_string()),
            ]
        );
    }

    #[test]
    fn rejects_invalid_stropped_names() {
        let mut lexer = Lexer::new(r#"`some.thing`"#);

        let token = lexer.next().expect("expected one token result");

        assert_eq!(token, Err(LexicalError::InvalidToken));
    }

    #[test]
    fn reports_invalid_tokens() {
        let mut lexer = Lexer::new("€");

        let token = lexer.next().expect("expected one token result");

        assert_eq!(token, Err(LexicalError::InvalidToken));
        assert!(lexer.next().is_none());
    }

    #[test]
    fn lexes_fresh_for_and_label_references() {
        let tokens: Vec<_> = Lexer::new(r#"\\symbol:for{x} freshFor (:my.block:)"#)
            .map(|item| item.expect("expected valid token").1)
            .collect();

        assert_eq!(
            tokens,
            vec![
                Token::CommandStart,
                Token::CommandStart,
                Token::Name("symbol".to_string()),
                Token::Colon,
                Token::Name("for".to_string()),
                Token::LBrace,
                Token::Name("x".to_string()),
                Token::RBrace,
                Token::FreshFor,
                Token::LabelRef(vec!["my".to_string(), "block".to_string()]),
            ]
        );

        // Multi-labels with commas are not valid label references
        let has_label_ref = Lexer::new(r#"(:l1, l2:)"#)
            .any(|item| matches!(item, Ok((_, Token::LabelRef(_), _))));
        assert!(!has_label_ref);
    }
}
