//! CLI for inspecting lexical tokens and the parsed syntax tree.
use flint::{build_ir, check, lex, parse};
use std::{env, fs, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let command = args.next();
    let path = args.next();
    let lex_mode = command.as_deref() == Some(std::ffi::OsStr::new("lex"));
    let parse_mode = command.as_deref() == Some(std::ffi::OsStr::new("parse"))
        || command.as_deref() == Some(std::ffi::OsStr::new("ast"));
    let typed_mode = command.as_deref() == Some(std::ffi::OsStr::new("types"));
    let check_mode = typed_mode || command.as_deref() == Some(std::ffi::OsStr::new("check"));
    let ir_mode = command.as_deref() == Some(std::ffi::OsStr::new("ir"));
    if !(lex_mode || parse_mode || check_mode || ir_mode)
        || path.is_none() || args.next().is_some()
    {
        eprintln!("Usage: flint <lex|parse|ast|check|types|ir> <source.flint>");
        return ExitCode::from(2);
    }
    let path = path.unwrap();
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("{}: {error}", path.to_string_lossy());
            return ExitCode::from(2);
        }
    };
    if ir_mode {
        let result = build_ir(&source);
        for error in &result.checked.syntax.lexical_diagnostics { eprintln!("{}:{error}", path.to_string_lossy()); }
        for error in &result.checked.syntax.diagnostics { eprintln!("{}:{error}", path.to_string_lossy()); }
        for error in &result.checked.semantic.diagnostics { eprintln!("{}:{error}", path.to_string_lossy()); }
        for error in &result.diagnostics { eprintln!("{}:{error}", path.to_string_lossy()); }
        if let Some(module) = &result.module { print!("{module}"); }
        return if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    if check_mode {
        let result = check(&source);
        for error in &result.syntax.lexical_diagnostics {
            eprintln!("{}:{error}", path.to_string_lossy());
        }
        for error in &result.syntax.diagnostics {
            eprintln!("{}:{error}", path.to_string_lossy());
        }
        for error in &result.semantic.diagnostics {
            eprintln!("{}:{error}", path.to_string_lossy());
        }
        if typed_mode {
            println!("Symbols:");
            for symbol in &result.semantic.symbols {
                println!("#{} {:?} {}: {}", symbol.id.0, symbol.kind, symbol.qualified_name,
                    symbol.ty.as_ref().map(ToString::to_string).unwrap_or_else(|| "-".into()));
            }
            println!("Typed expressions:");
            let mut expressions: Vec<_> = result.semantic.expressions.iter().collect();
            expressions.sort_by_key(|(span,_)| (span.start.byte, span.end.byte));
            for (span,info) in expressions {
                println!("{}:{} {:?}: {} {:?}", span.start.line, span.start.column,
                    span.text(&source).unwrap_or(""), info.ty, info.symbol);
            }
        }
        if result.is_ok() {
            println!("Syntax and semantic checks passed.");
            return ExitCode::SUCCESS;
        }
        return ExitCode::FAILURE;
    }
    if parse_mode {
        let result = parse(&source);
        println!("{:#?}", result.program);
        for error in &result.lexical_diagnostics {
            eprintln!("{}:{error}", path.to_string_lossy());
        }
        for error in &result.diagnostics {
            eprintln!("{}:{error}", path.to_string_lossy());
        }
        return if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    let result = lex(&source);
    for token in &result.tokens {
        let p = token.span.start;
        println!("{}:{}\t{:?}\t{:?}", p.line, p.column, token.kind, token.text(&source).unwrap());
    }
    for error in &result.diagnostics {
        eprintln!("{}:{error}", path.to_string_lossy());
    }
    if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
