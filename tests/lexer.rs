use flint::{lex, ErrorKind, Keyword as K, PrimitiveType as P, Radix as R, Symbol as S, TokenKind as T};

fn kinds(source: &str) -> Vec<T> {
    let result = lex(source);
    assert!(result.is_ok(), "unexpected diagnostics: {:?}", result.diagnostics);
    result.tokens.into_iter().map(|t| t.kind).collect()
}

#[test]
fn empty_source_has_eof() {
    assert_eq!(kinds(""), [T::Eof]);
    assert_eq!(kinds("  // x\n /* comment */ "), [T::Eof]);
}

#[test]
fn keywords_types_and_identifiers_are_distinct() {
    assert_eq!(kinds("fn main(let_value: u64) -> void { let mut a: bool = true; }"),
        [T::Keyword(K::Fn), T::Identifier, T::Symbol(S::LeftParen), T::Identifier,
         T::Symbol(S::Colon), T::Primitive(P::U64), T::Symbol(S::RightParen),
         T::Symbol(S::Arrow), T::Primitive(P::Void), T::Symbol(S::LeftBrace),
         T::Keyword(K::Let), T::Keyword(K::Mut), T::Identifier, T::Symbol(S::Colon),
         T::Primitive(P::Bool), T::Symbol(S::Equal), T::Boolean(true),
         T::Symbol(S::Semicolon), T::Symbol(S::RightBrace), T::Eof]);
    assert_eq!(kinds("asm_value let2 _ U64 false null"), [
        T::Identifier, T::Identifier, T::Identifier, T::Identifier,
        T::Boolean(false), T::Keyword(K::Null), T::Eof]);
}

#[test]
fn integer_radix_suffix_and_separators() {
    assert_eq!(kinds("42 1_000i32 0xDEAD_BEEFu64 0o755u16 0b1010u8 0Xffusize"), [
        T::Integer {radix: R::Decimal, suffix: None},
        T::Integer {radix: R::Decimal, suffix: Some(P::I32)},
        T::Integer {radix: R::Hexadecimal, suffix: Some(P::U64)},
        T::Integer {radix: R::Octal, suffix: Some(P::U16)},
        T::Integer {radix: R::Binary, suffix: Some(P::U8)},
        T::Integer {radix: R::Hexadecimal, suffix: Some(P::Usize)},
        T::Eof]);
}

#[test]
fn floats_and_ranges() {
    assert_eq!(kinds("3.14 1e-3f64 1f32 1..2 3..=4 5.member"), [
        T::Float {suffix: None}, T::Float {suffix: Some(P::F64)},
        T::Float {suffix: Some(P::F32)},
        T::Integer {radix: R::Decimal, suffix: None}, T::Symbol(S::Range),
        T::Integer {radix: R::Decimal, suffix: None},
        T::Integer {radix: R::Decimal, suffix: None}, T::Symbol(S::RangeInclusive),
        T::Integer {radix: R::Decimal, suffix: None},
        T::Integer {radix: R::Decimal, suffix: None}, T::Symbol(S::Dot),
        T::Identifier, T::Eof]);
}

#[test]
fn malformed_numbers_are_not_split_into_valid_tokens() {
    for input in ["0x", "0b102", "0o8", "123abc", "1__2", "1_", "0x_1", "1e+", "1.2u32", "2bool", "0b1f64", "1e_1"] {
        let result = lex(input);
        assert_eq!(result.tokens.len(), 2, "{input}");
        assert_eq!(result.tokens[0].kind, T::Error, "{input}");
        assert_eq!(result.tokens[0].text(input), Some(input));
        assert_eq!(result.diagnostics[0].kind, ErrorKind::InvalidNumber);
    }
}

#[test]
fn no_numeric_overflow_in_lexer() {
    let arbitrarily_large = "999999999999999999999999999999999999999999999999u8";
    assert_eq!(kinds(arbitrarily_large)[0], T::Integer {radix: R::Decimal, suffix: Some(P::U8)});
}

#[test]
fn longest_match_symbols() {
    use S::*;
    let symbols = [LeftParen, RightParen, LeftBrace, RightBrace, LeftBracket,
        RightBracket, Semicolon, Comma, Colon, Scope, Dot, Range, RangeInclusive,
        Ellipsis, Arrow, FatArrow, At, Hash, Question, Plus, Minus, Star, Slash,
        Percent, Equal, EqualEqual, NotEqual, Less, LessEqual, Greater,
        GreaterEqual, Bang, And, Or, Xor, Tilde, LogicalAnd, LogicalOr,
        ShiftLeft, ShiftRight, PlusEqual, MinusEqual, StarEqual, SlashEqual,
        PercentEqual, AndEqual, OrEqual, XorEqual, ShiftLeftEqual, ShiftRightEqual];
    for symbol in symbols {
        assert_eq!(kinds(symbol.spelling()), [T::Symbol(symbol), T::Eof]);
    }
    assert_eq!(kinds("a>>=b&&c->d"), [T::Identifier, T::Symbol(ShiftRightEqual),
        T::Identifier, T::Symbol(LogicalAnd), T::Identifier, T::Symbol(Arrow),
        T::Identifier, T::Eof]);
}

#[test]
fn nested_comments_ignored() {
    assert_eq!(kinds("let/* outer /* inner */ outer */name // ;\n: i32"),
        [T::Keyword(K::Let), T::Identifier, T::Symbol(S::Colon), T::Primitive(P::I32), T::Eof]);
    let result = lex("/* no end");
    assert_eq!(result.diagnostics[0].kind, ErrorKind::UnterminatedComment);
    assert_eq!(result.tokens.last().unwrap().kind, T::Eof);
}

#[test]
fn string_and_character_escapes() {
    let input = r#""hello\n\t\r\0\\\"\x41\u{1f600}" 'ї' '\'' '\u{1F600}'"#;
    assert_eq!(kinds(input), [T::String, T::Character, T::Character, T::Character, T::Eof]);
    for input in [r#""\q""#, r#""\xG1""#, r#""\u{D800}""#, r#""\u{110000}""#, r#""\u{}""#] {
        assert_eq!(lex(input).diagnostics[0].kind, ErrorKind::InvalidEscape, "{input}");
    }
    assert_eq!(lex("''").diagnostics[0].kind, ErrorKind::InvalidCharacterLength);
    assert_eq!(lex("'ab'").diagnostics[0].kind, ErrorKind::InvalidCharacterLength);
}

#[test]
fn unterminated_literals_recover_at_newline() {
    let result = lex("\"open\nlet x");
    assert_eq!(result.diagnostics[0].kind, ErrorKind::UnterminatedString);
    assert_eq!(result.tokens[1].kind, T::Keyword(K::Let));
    assert_eq!(result.tokens[1].span.start.line, 2);
    assert_eq!(lex("'x").diagnostics[0].kind, ErrorKind::UnterminatedCharacter);
}

#[test]
fn asm_body_is_exact_and_flint_lexing_resumes() {
    let body = "\n  mov eax, [rbx + 8]\n  add x0, x1, #1\n  ; } this is a comment\n  // }\n  /* { /* } */ } */\n  .ascii \"}\\\"{\"\n  db '}'\n  {operand}\n";
    let source = format!("asm /* gap */ {{{body}}} let x: u8;");
    let result = lex(&source);
    assert!(result.is_ok(), "{:?}", result.diagnostics);
    assert_eq!(result.tokens[0].kind, T::Keyword(K::Asm));
    match result.tokens[1].kind {
        T::AsmBlock {body: range} => assert_eq!(range.text(&source), Some(body)),
        other => panic!("expected assembly, got {other:?}"),
    }
    assert_eq!(result.tokens[1].text(&source), Some(format!("{{{body}}}").as_str()));
    assert_eq!(result.tokens[2].kind, T::Keyword(K::Let));
}

#[test]
fn asm_empty_or_adjacent_blocks_and_missing_braces() {
    let result = lex("asm{} asm{nop}");
    assert!(result.is_ok());
    assert!(matches!(result.tokens[1].kind, T::AsmBlock {..}));
    assert!(matches!(result.tokens[3].kind, T::AsmBlock {..}));
    let result = lex("asm let x;");
    assert_eq!(result.diagnostics[0].kind, ErrorKind::ExpectedAsmBlock);
    assert_eq!(result.tokens[1].kind, T::Keyword(K::Let));
    assert_eq!(lex("asm").diagnostics[0].kind, ErrorKind::ExpectedAsmBlock);
    assert_eq!(lex("asm{ nop").diagnostics[0].kind, ErrorKind::UnterminatedAsmBlock);
}

#[test]
fn unicode_byte_offsets_and_crlf_locations() {
    let input = "\u{feff}\"ї😊\"\r\nlet\rmut";
    let result = lex(input);
    assert!(result.is_ok());
    assert_eq!(result.tokens[0].span.start.byte, 3);
    assert_eq!(result.tokens[0].span.start.column, 1);
    assert_eq!(result.tokens[0].span.end.column, 5);
    assert_eq!(result.tokens[0].text(input), Some("\"ї😊\""));
    assert_eq!(result.tokens[1].span.start.line, 2);
    assert_eq!(result.tokens[1].span.start.column, 1);
    assert_eq!(result.tokens[2].span.start.line, 3);
}

#[test]
fn unexpected_characters_recover_and_eof_is_always_present() {
    let input = "$ ї let";
    let result = lex(input);
    assert_eq!(result.diagnostics.len(), 2);
    assert_eq!(result.tokens[0].kind, T::Error);
    assert_eq!(result.tokens[1].text(input), Some("ї"));
    assert_eq!(result.tokens[2].kind, T::Keyword(K::Let));
    assert_eq!(result.tokens.last().unwrap().kind, T::Eof);
    assert_eq!(result.tokens.last().unwrap().span.start.byte, input.len());
}

#[test]
fn source_spans_are_ordered_and_valid_even_on_errors() {
    for input in ["", "asm { a {b} }", "0b15 1__2", "\"😊\"/*x*/", "a\r\nb\r$",
        "asm /*oops", "'\\", "\"\\u{zzz}\"", "/* /* */", "asm{ \"unterminated"] {
        let output = lex(input);
        let mut end = 0;
        for token in output.tokens {
            assert!(token.span.start.byte >= end, "{input:?}");
            assert!(token.span.start.byte <= token.span.end.byte);
            assert!(token.text(input).is_some());
            end = token.span.end.byte;
        }
        assert_eq!(end, input.len());
        for diagnostic in output.diagnostics {
            assert!(diagnostic.span.text(input).is_some());
        }
    }
}

#[test]
fn example_file_lexes_without_errors() {
    assert!(lex(include_str!("../examples/hello.flint")).is_ok());
}
