//! Minimal CLI for inspecting the lexer; not yet a compiler.
use flint::lex;
use std::{env, fs, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let command = args.next();
    let path = args.next();
    if command.as_deref() != Some(std::ffi::OsStr::new("lex"))
        || path.is_none() || args.next().is_some()
    {
        eprintln!("Usage: flint lex <source.flint>");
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
