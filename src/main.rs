mod config;

use std::env;
use std::io::{self, IsTerminal, Read, Write};
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_PRECISION: usize = 12;
const MAX_PRECISION: usize = 15;
const MAX_NESTING: usize = 256;
const MAX_STDIN_BYTES: u64 = 1024 * 1024;
const I64_MIN_F: f64 = -9_223_372_036_854_775_808.0;
const I64_MAX_EXCLUSIVE: f64 = 9_223_372_036_854_775_808.0;

const EXIT_OK: u8 = 0;
const EXIT_FAILURE: u8 = 1;
const EXIT_USAGE: u8 = 2;

fn main() -> ExitCode {
    ExitCode::from(run())
}

fn run() -> u8 {
    let args = match env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(args) => args,
        Err(_) => return usage_error("arguments must be valid UTF-8"),
    };
    let opts = match parse_args(args) {
        Ok(Some(opts)) => opts,
        Ok(None) => return EXIT_OK,
        Err(msg) => return usage_error(&msg),
    };
    if !opts.each && opts.expression.is_none() && io::stdin().is_terminal() {
        return match print_help() {
            Ok(()) => EXIT_OK,
            Err(msg) => runtime_error(&msg),
        };
    }

    let config = match config::load() {
        Ok(config) => config,
        Err(msg) => return runtime_error(&msg),
    };
    let precision = opts
        .precision
        .or(config.precision)
        .unwrap_or(DEFAULT_PRECISION);

    if opts.each {
        return run_each(&opts, precision);
    }

    let source = match resolve_expression(&opts) {
        Ok(source) => source,
        Err(InputError::Usage(msg)) => return usage_error(&msg),
        Err(InputError::Runtime(msg)) => return runtime_error(&msg),
    };

    match evaluate(&source) {
        Ok(value) => match result_line(&source, value, precision, &opts) {
            Ok(line) => match emit(&line) {
                Ok(()) => EXIT_OK,
                Err(msg) => runtime_error(&msg),
            },
            Err(msg) => runtime_error(&format!("{}: {msg}", printable(&source))),
        },
        Err(err) => report_error(&source, &err.message(&source), opts.json),
    }
}

fn result_line(
    source: &str,
    value: f64,
    precision: usize,
    opts: &Options,
) -> Result<String, String> {
    let display = format_result(value, precision, opts.base)?;
    Ok(if opts.json {
        format!(
            "{{\"expression\":{},\"value\":{},\"display\":{}}}",
            json_string(source),
            json_number(value),
            json_string(&display)
        )
    } else {
        display
    })
}

fn error_line(source: &str, msg: &str, json: bool) -> String {
    if json {
        format!(
            "{{\"expression\":{},\"error\":{}}}",
            json_string(source),
            json_string(msg)
        )
    } else {
        String::new()
    }
}

fn report_error(source: &str, msg: &str, json: bool) -> u8 {
    if json {
        if let Err(write_err) = emit(&error_line(source, msg, json)) {
            return runtime_error(&write_err);
        }
    } else {
        eprintln!("calc: {}: {msg}", printable(source));
    }
    EXIT_FAILURE
}

fn run_each(opts: &Options, precision: usize) -> u8 {
    let input = match read_stdin_raw() {
        Ok(input) => input,
        Err(InputError::Usage(msg)) => return usage_error(&msg),
        Err(InputError::Runtime(msg)) => return runtime_error(&msg),
    };

    let mut failed = false;
    for (index, line) in input.lines().enumerate() {
        let source = line.trim();
        if source.is_empty() {
            continue;
        }
        let outcome = match evaluate(source) {
            Ok(value) => result_line(source, value, precision, opts),
            Err(err) => Err(err.message(source)),
        };
        match outcome {
            Ok(line) => {
                if let Err(msg) = emit(&line) {
                    return runtime_error(&msg);
                }
            }
            Err(msg) => {
                failed = true;
                if let Err(write_err) = report_line_error(index + 1, source, &msg, opts.json) {
                    return runtime_error(&write_err);
                }
            }
        }
    }

    if failed { EXIT_FAILURE } else { EXIT_OK }
}

fn report_line_error(number: usize, source: &str, msg: &str, json: bool) -> Result<(), String> {
    if json {
        emit(&error_line(source, msg, json))
    } else {
        eprintln!("calc: line {number}: {msg}");
        Ok(())
    }
}

fn usage_error(msg: &str) -> u8 {
    eprintln!("calc: {msg}");
    EXIT_USAGE
}

fn printable(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

fn runtime_error(msg: &str) -> u8 {
    eprintln!("calc: {msg}");
    EXIT_FAILURE
}

struct Options {
    json: bool,
    precision: Option<usize>,
    base: Option<u32>,
    each: bool,
    expression: Option<String>,
}

fn parse_args(args: Vec<String>) -> Result<Option<Options>, String> {
    let mut json = false;
    let mut precision = None;
    let mut base = None;
    let mut each = false;
    let mut parts: Vec<String> = Vec::new();
    let mut args = args.into_iter();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help()?;
                return Ok(None);
            }
            "-V" | "--version" => {
                emit(&format!("calc {VERSION}"))?;
                return Ok(None);
            }
            "-j" | "--json" => json = true,
            "--each" => each = true,
            "-p" | "--precision" => match args.next() {
                Some(value) => precision = Some(parse_precision(&value)?),
                None => return Err("option `--precision` requires a value".into()),
            },
            "-b" | "--base" => match args.next() {
                Some(value) => base = Some(parse_base(&value)?),
                None => return Err("option `--base` requires a value".into()),
            },
            "--" => {
                parts.extend(args);
                break;
            }
            _ => {
                if let Some(value) = arg.strip_prefix("--precision=") {
                    precision = Some(parse_precision(value)?);
                } else if let Some(value) = arg.strip_prefix("--base=") {
                    base = Some(parse_base(value)?);
                } else if let Some(value) = arg.strip_prefix("-p") {
                    precision = Some(parse_precision(value)?);
                } else if let Some(value) = arg.strip_prefix("-b") {
                    base = Some(parse_base(value)?);
                } else if arg.starts_with("--") {
                    return Err(format!("unknown option `{arg}`"));
                } else {
                    parts.push(arg);
                }
            }
        }
    }

    if each && !parts.is_empty() {
        return Err("`--each` reads expressions from stdin and takes no expression".into());
    }
    if base.is_some() && json {
        return Err("`--base` cannot be combined with `--json`".into());
    }

    Ok(Some(Options {
        json,
        precision,
        base,
        each,
        expression: if parts.is_empty() {
            None
        } else {
            Some(parts.join(" "))
        },
    }))
}

fn parse_base(value: &str) -> Result<u32, String> {
    match value.parse::<u32>() {
        Ok(n) if (2..=36).contains(&n) => Ok(n),
        _ => Err(format!(
            "invalid base `{value}`: expected an integer from 2 to 36"
        )),
    }
}

fn parse_precision(value: &str) -> Result<usize, String> {
    match value.parse::<usize>() {
        Ok(n) if n <= MAX_PRECISION => Ok(n),
        _ => Err(format!(
            "invalid precision `{value}`: expected an integer from 0 to {MAX_PRECISION}"
        )),
    }
}

enum InputError {
    Usage(String),
    Runtime(String),
}

fn resolve_expression(opts: &Options) -> Result<String, InputError> {
    if let Some(expression) = &opts.expression {
        if expression.trim() == "-" {
            return read_stdin();
        }
        if !expression.trim().is_empty() {
            return Ok(expression.trim().to_string());
        }
    }

    if io::stdin().is_terminal() {
        return Err(InputError::Usage(
            "no expression given (try `calc --help`)".into(),
        ));
    }

    read_stdin()
}

fn read_stdin() -> Result<String, InputError> {
    let input = read_stdin_raw()?;
    let input = input.trim();
    if input.is_empty() {
        return Err(InputError::Usage("empty expression".into()));
    }
    Ok(input.to_string())
}

fn read_stdin_raw() -> Result<String, InputError> {
    let mut input = String::new();
    io::stdin()
        .lock()
        .take(MAX_STDIN_BYTES + 1)
        .read_to_string(&mut input)
        .map_err(|e| InputError::Runtime(format!("cannot read stdin: {e}")))?;

    if input.len() as u64 > MAX_STDIN_BYTES {
        return Err(InputError::Usage(format!(
            "input exceeds the {MAX_STDIN_BYTES}-byte stdin limit"
        )));
    }
    Ok(input.trim_start_matches('\u{feff}').to_string())
}

fn emit(line: &str) -> Result<(), String> {
    let mut stdout = io::stdout().lock();
    match writeln!(stdout, "{line}") {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(e) => Err(format!("cannot write output: {e}")),
    }
}

fn print_help() -> Result<(), String> {
    emit(&format!(
        "\
A Rust CLI to evaluate arithmetic expressions

Usage:
  calc [OPTIONS] <EXPRESSION>...
  calc [OPTIONS] -
  ... | calc [OPTIONS]
  ... | calc --each

Arguments:
  <EXPRESSION>  Arithmetic expression; multiple arguments are joined with spaces

Options:
  -j, --json            Print a JSON object instead of plain text
  -p, --precision <N>   Decimal places for output, 0-15 [default: {DEFAULT_PRECISION}]
  -b, --base <N>        Print integer results in base 2-36
      --each            Evaluate one expression per stdin line
  -h, --help            Print help
  -V, --version         Print version

Operators:
  +  -  *  /  %  ^  ( )  **
  % is modulo, ^ and ** are exponentiation

Functions:
  sqrt cbrt abs ln log log2 exp sin cos tan asin acos atan hypot
  floor ceil round trunc sign pow atan2 min max
  gcd lcm fact band bor bxor bnot shl shr

Constants:
  pi e tau

Numbers:
  Decimal, scientific notation, and _ separators: 3.5, 1e-3, 1_000
  Base prefixes: 0xff, 0o17, 0b1010",
    ))
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    LParen,
    RParen,
    Comma,
}

#[derive(Debug)]
struct Error {
    msg: String,
    pos: usize,
}

impl Error {
    fn new(msg: impl Into<String>, pos: usize) -> Self {
        Self {
            msg: msg.into(),
            pos,
        }
    }

    fn message(&self, source: &str) -> String {
        format!("{} at column {}", self.msg, column(source, self.pos))
    }
}

fn column(source: &str, pos: usize) -> usize {
    source[..pos.min(source.len())].chars().count() + 1
}

fn lex(source: &str) -> Result<Vec<(Token, usize)>, Error> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'0'..=b'9' | b'.' => {
                let start = i;
                if bytes[i] == b'0'
                    && let Some(radix) = bytes.get(i + 1).and_then(|byte| radix_prefix(*byte))
                {
                    i += 2;
                    let digits_start = i;
                    let mut value = 0.0;
                    let mut digits = 0;
                    while i < bytes.len() {
                        if bytes[i] == b'_' {
                            i += 1;
                            continue;
                        }
                        let Some(digit) = radix_digit(bytes[i], radix) else {
                            break;
                        };
                        value = value * radix as f64 + digit as f64;
                        digits += 1;
                        i += 1;
                    }
                    if digits == 0 {
                        return Err(Error::new(
                            format!("invalid base-{radix} number `{}`", &source[start..i]),
                            start,
                        ));
                    }
                    let literal = &source[digits_start..i];
                    if !valid_radix_separators(literal, radix) {
                        return Err(Error::new(
                            format!("invalid number `{literal}`"),
                            digits_start,
                        ));
                    }
                    if !value.is_finite() {
                        return Err(Error::new(
                            format!("number `{}` is out of range", &source[start..i]),
                            start,
                        ));
                    }
                    tokens.push((Token::Number(value), start));
                    continue;
                }
                let mut number = String::new();

                while i < bytes.len() {
                    match bytes[i] {
                        c if c.is_ascii_digit() || c == b'.' => {
                            number.push(c as char);
                            i += 1;
                        }
                        b'_' => i += 1,
                        _ => break,
                    }
                }

                let mantissa = &source[start..i];
                if !valid_separators(mantissa) {
                    return Err(Error::new(format!("invalid number `{mantissa}`"), start));
                }

                if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
                    number.push('e');
                    i += 1;
                    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                        number.push(bytes[i] as char);
                        i += 1;
                    }
                    let exponent_start = i;
                    let mut digits = 0;
                    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        if bytes[i].is_ascii_digit() {
                            number.push(bytes[i] as char);
                            digits += 1;
                        }
                        i += 1;
                    }
                    if digits == 0 {
                        return Err(Error::new("invalid exponent", i));
                    }
                    let exponent = &source[exponent_start..i];
                    if !valid_separators(exponent) {
                        return Err(Error::new("invalid exponent", exponent_start));
                    }
                }

                let value = number
                    .parse::<f64>()
                    .map_err(|_| Error::new(format!("invalid number `{mantissa}`"), start))?;
                if !value.is_finite() {
                    return Err(Error::new(
                        format!("number `{number}` is out of range"),
                        start,
                    ));
                }
                tokens.push((Token::Number(value), start));
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let name = source[start..i].to_ascii_lowercase();
                tokens.push((Token::Ident(name), start));
            }
            b'+' => {
                tokens.push((Token::Plus, i));
                i += 1;
            }
            b'-' => {
                tokens.push((Token::Minus, i));
                i += 1;
            }
            b'*' => {
                if bytes.get(i + 1) == Some(&b'*') {
                    tokens.push((Token::Caret, i));
                    i += 2;
                } else {
                    tokens.push((Token::Star, i));
                    i += 1;
                }
            }
            b'/' => {
                tokens.push((Token::Slash, i));
                i += 1;
            }
            b'%' => {
                tokens.push((Token::Percent, i));
                i += 1;
            }
            b'^' => {
                tokens.push((Token::Caret, i));
                i += 1;
            }
            b'(' => {
                tokens.push((Token::LParen, i));
                i += 1;
            }
            b')' => {
                tokens.push((Token::RParen, i));
                i += 1;
            }
            b',' => {
                tokens.push((Token::Comma, i));
                i += 1;
            }
            _ => {
                let ch = source[i..].chars().next().unwrap_or('?');
                return Err(Error::new(format!("unexpected character `{ch}`"), i));
            }
        }
    }

    Ok(tokens)
}

fn valid_separators(literal: &str) -> bool {
    let bytes = literal.as_bytes();
    bytes.iter().enumerate().all(|(index, byte)| {
        *byte != b'_'
            || (index > 0
                && index + 1 < bytes.len()
                && bytes[index - 1].is_ascii_digit()
                && bytes[index + 1].is_ascii_digit())
    })
}

fn valid_radix_separators(literal: &str, radix: u32) -> bool {
    let bytes = literal.as_bytes();
    bytes.iter().enumerate().all(|(index, byte)| {
        *byte != b'_'
            || (index > 0
                && index + 1 < bytes.len()
                && radix_digit(bytes[index - 1], radix).is_some()
                && radix_digit(bytes[index + 1], radix).is_some())
    })
}

fn radix_prefix(byte: u8) -> Option<u32> {
    match byte {
        b'x' | b'X' => Some(16),
        b'o' | b'O' => Some(8),
        b'b' | b'B' => Some(2),
        _ => None,
    }
}

fn radix_digit(byte: u8, radix: u32) -> Option<u32> {
    (byte as char).to_digit(radix)
}

fn evaluate(source: &str) -> Result<f64, Error> {
    let tokens = lex(source)?;
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
        end: source.len(),
        depth: 0,
    };

    let value = parser.expression()?;
    if let Some((token, pos)) = parser.peek_token() {
        return Err(Error::new(format!("unexpected {}", describe(token)), pos));
    }
    Ok(value)
}

struct Parser<'a> {
    tokens: &'a [(Token, usize)],
    pos: usize,
    end: usize,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos).map(|(token, _)| token)
    }

    fn peek_token(&self) -> Option<(&Token, usize)> {
        self.tokens.get(self.pos).map(|(token, pos)| (token, *pos))
    }

    fn position(&self) -> usize {
        self.tokens
            .get(self.pos)
            .map(|(_, pos)| *pos)
            .unwrap_or(self.end)
    }

    fn nested(&mut self, parse: fn(&mut Self) -> Result<f64, Error>) -> Result<f64, Error> {
        if self.depth >= MAX_NESTING {
            return Err(Error::new(
                format!("expression nesting exceeds {MAX_NESTING} levels"),
                self.position(),
            ));
        }
        self.depth += 1;
        let result = parse(self);
        self.depth -= 1;
        result
    }

    fn expression(&mut self) -> Result<f64, Error> {
        let mut value = self.term()?;
        loop {
            match self.peek() {
                Some(Token::Plus) => {
                    self.pos += 1;
                    value += self.term()?;
                }
                Some(Token::Minus) => {
                    self.pos += 1;
                    value -= self.term()?;
                }
                _ => return Ok(value),
            }
        }
    }

    fn term(&mut self) -> Result<f64, Error> {
        let mut value = self.unary()?;
        loop {
            match self.peek() {
                Some(Token::Star) => {
                    self.pos += 1;
                    value *= self.unary()?;
                }
                Some(Token::Slash) => {
                    self.pos += 1;
                    value /= self.unary()?;
                }
                Some(Token::Percent) => {
                    self.pos += 1;
                    value %= self.unary()?;
                }
                _ => return Ok(value),
            }
        }
    }

    fn unary(&mut self) -> Result<f64, Error> {
        match self.peek() {
            Some(Token::Minus) => {
                self.pos += 1;
                Ok(-self.nested(Parser::unary)?)
            }
            Some(Token::Plus) => {
                self.pos += 1;
                self.nested(Parser::unary)
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> Result<f64, Error> {
        let base = self.primary()?;
        if self.peek() == Some(&Token::Caret) {
            self.pos += 1;
            let exponent = self.nested(Parser::unary)?;
            Ok(base.powf(exponent))
        } else {
            Ok(base)
        }
    }

    fn primary(&mut self) -> Result<f64, Error> {
        let Some((token, pos)) = self.peek_token().map(|(t, p)| (t.clone(), p)) else {
            return Err(Error::new("unexpected end of expression", self.end));
        };
        self.pos += 1;

        match token {
            Token::Number(value) => Ok(value),
            Token::LParen => {
                let value = self.nested(Parser::expression)?;
                match self.peek() {
                    Some(Token::RParen) => {
                        self.pos += 1;
                        Ok(value)
                    }
                    _ => Err(Error::new("expected `)`", self.position())),
                }
            }
            Token::Ident(name) => {
                if self.peek() == Some(&Token::LParen) {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if self.peek() != Some(&Token::RParen) {
                        loop {
                            args.push(self.nested(Parser::expression)?);
                            if self.peek() == Some(&Token::Comma) {
                                self.pos += 1;
                            } else {
                                break;
                            }
                        }
                    }
                    match self.peek() {
                        Some(Token::RParen) => self.pos += 1,
                        _ => return Err(Error::new("expected `)`", self.position())),
                    }
                    call(&name, &args, pos)
                } else {
                    constant(&name, pos)
                }
            }
            other => Err(Error::new(format!("unexpected {}", describe(&other)), pos)),
        }
    }
}

fn describe(token: &Token) -> String {
    match token {
        Token::Number(_) => "number".into(),
        Token::Ident(name) => format!("identifier `{name}`"),
        Token::Plus => "`+`".into(),
        Token::Minus => "`-`".into(),
        Token::Star => "`*`".into(),
        Token::Slash => "`/`".into(),
        Token::Percent => "`%`".into(),
        Token::Caret => "`^`".into(),
        Token::LParen => "`(`".into(),
        Token::RParen => "`)`".into(),
        Token::Comma => "`,`".into(),
    }
}

fn constant(name: &str, pos: usize) -> Result<f64, Error> {
    match name {
        "pi" => Ok(std::f64::consts::PI),
        "e" => Ok(std::f64::consts::E),
        "tau" => Ok(std::f64::consts::TAU),
        _ => Err(Error::new(format!("unknown identifier `{name}`"), pos)),
    }
}

fn arity(name: &str, expected: usize, got: usize, pos: usize) -> Error {
    let plural = if expected == 1 { "" } else { "s" };
    Error::new(
        format!("`{name}` takes {expected} argument{plural}, got {got}"),
        pos,
    )
}

fn call(name: &str, args: &[f64], pos: usize) -> Result<f64, Error> {
    let check = |expected: usize| -> Result<(), Error> {
        if args.len() == expected {
            Ok(())
        } else {
            Err(arity(name, expected, args.len(), pos))
        }
    };
    let one = |f: fn(f64) -> f64| -> Result<f64, Error> {
        check(1)?;
        Ok(f(args[0]))
    };
    let two = |f: fn(f64, f64) -> f64| -> Result<f64, Error> {
        check(2)?;
        Ok(f(args[0], args[1]))
    };

    match name {
        "sqrt" => one(f64::sqrt),
        "cbrt" => one(f64::cbrt),
        "abs" => one(f64::abs),
        "ln" => one(f64::ln),
        "log" => one(f64::log10),
        "log2" => one(f64::log2),
        "exp" => one(f64::exp),
        "sin" => one(f64::sin),
        "cos" => one(f64::cos),
        "tan" => one(f64::tan),
        "asin" => one(f64::asin),
        "acos" => one(f64::acos),
        "atan" => one(f64::atan),
        "floor" => one(f64::floor),
        "ceil" => one(f64::ceil),
        "round" => one(f64::round),
        "trunc" => one(f64::trunc),
        "sign" => one(|value| if value == 0.0 { 0.0 } else { value.signum() }),
        "pow" => two(f64::powf),
        "atan2" => two(f64::atan2),
        "hypot" => two(f64::hypot),
        "min" => extremum(name, args, pos, true),
        "max" => extremum(name, args, pos, false),
        "gcd" => {
            let values = integers(name, args, pos, 2)?;
            Ok(gcd(values[0], values[1]) as f64)
        }
        "lcm" => {
            let values = integers(name, args, pos, 2)?;
            lcm(values[0], values[1])
                .map(|value| value as f64)
                .ok_or_else(|| {
                    Error::new(
                        format!("`lcm` overflows for {} and {}", values[0], values[1]),
                        pos,
                    )
                })
        }
        "fact" => {
            let values = integers(name, args, pos, 1)?;
            factorial(values[0])
                .ok_or_else(|| Error::new("`fact` takes an integer from 0 to 170", pos))
        }
        "bnot" => {
            let values = integers(name, args, pos, 1)?;
            Ok((!values[0]) as f64)
        }
        "band" | "bor" | "bxor" | "shl" | "shr" => bitwise(name, args, pos),
        _ => Err(Error::new(format!("unknown function `{name}`"), pos)),
    }
}

fn extremum(name: &str, args: &[f64], pos: usize, minimum: bool) -> Result<f64, Error> {
    let Some((first, rest)) = args.split_first() else {
        return Err(Error::new(
            format!("`{name}` takes at least 1 argument"),
            pos,
        ));
    };
    let mut value = *first;
    for argument in rest {
        value = if minimum {
            value.min(*argument)
        } else {
            value.max(*argument)
        };
    }
    Ok(value)
}

fn integers(name: &str, args: &[f64], pos: usize, expected: usize) -> Result<Vec<i64>, Error> {
    if args.len() != expected {
        return Err(arity(name, expected, args.len(), pos));
    }
    args.iter()
        .map(|value| integer(name, *value, pos))
        .collect()
}

fn integer(name: &str, value: f64, pos: usize) -> Result<i64, Error> {
    if value.is_finite() && value.fract() == 0.0 && (I64_MIN_F..I64_MAX_EXCLUSIVE).contains(&value)
    {
        Ok(value as i64)
    } else {
        Err(Error::new(
            format!("`{name}` takes integer arguments, got {value}"),
            pos,
        ))
    }
}

fn bitwise(name: &str, args: &[f64], pos: usize) -> Result<f64, Error> {
    let values = integers(name, args, pos, 2)?;
    let (left, right) = (values[0], values[1]);
    let result = match name {
        "band" => left & right,
        "bor" => left | right,
        "bxor" => left ^ right,
        "shl" => left.wrapping_shl(shift_amount(name, right, pos)?),
        "shr" => left.wrapping_shr(shift_amount(name, right, pos)?),
        _ => unreachable!("bitwise handles a fixed set of names"),
    };
    Ok(result as f64)
}

fn shift_amount(name: &str, value: i64, pos: usize) -> Result<u32, Error> {
    if (0..64).contains(&value) {
        Ok(value as u32)
    } else {
        Err(Error::new(
            format!("`{name}` shift must be from 0 to 63"),
            pos,
        ))
    }
}

fn gcd(left: i64, right: i64) -> u64 {
    let mut left = left.unsigned_abs();
    let mut right = right.unsigned_abs();
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

fn lcm(left: i64, right: i64) -> Option<u64> {
    if left == 0 || right == 0 {
        return Some(0);
    }
    (left.unsigned_abs() / gcd(left, right)).checked_mul(right.unsigned_abs())
}

fn factorial(value: i64) -> Option<f64> {
    if !(0..=170).contains(&value) {
        return None;
    }
    let mut result = 1.0;
    for number in 1..=value {
        result *= number as f64;
    }
    Some(result)
}

fn format_number(value: f64, precision: usize) -> String {
    if value.is_nan() {
        return "nan".into();
    }
    if value.is_infinite() {
        return if value.is_sign_positive() {
            "inf".into()
        } else {
            "-inf".into()
        };
    }
    if value == 0.0 {
        return "0".into();
    }

    let magnitude = value.abs();
    if !(1e-6..1e16).contains(&magnitude) {
        return trim_exponent(format!("{:.*e}", precision.saturating_sub(1), value));
    }

    let mut text = format!("{value:.precision$}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" {
        text = "0".into();
    }
    text
}

fn format_result(value: f64, precision: usize, base: Option<u32>) -> Result<String, String> {
    match base {
        Some(base) => format_integer(value, base),
        None => Ok(format_number(value, precision)),
    }
}

fn format_integer(value: f64, base: u32) -> Result<String, String> {
    if !value.is_finite() || value.fract() != 0.0 {
        return Err(format!(
            "cannot print {value} in base {base}: not an integer"
        ));
    }
    if !(I64_MIN_F..I64_MAX_EXCLUSIVE).contains(&value) {
        return Err(format!("cannot print {value} in base {base}: out of range"));
    }
    if value == 0.0 {
        return Ok("0".into());
    }

    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let number = value as i64;
    let mut magnitude = number.unsigned_abs();
    let mut reversed = String::new();
    while magnitude > 0 {
        reversed.push(digits[(magnitude % base as u64) as usize] as char);
        magnitude /= base as u64;
    }

    let prefix = match base {
        2 => "0b",
        8 => "0o",
        16 => "0x",
        _ => "",
    };
    let mut text = String::with_capacity(prefix.len() + reversed.len() + 1);
    if number < 0 {
        text.push('-');
    }
    text.push_str(prefix);
    text.extend(reversed.chars().rev());
    Ok(text)
}

fn trim_exponent(text: String) -> String {
    let Some((mantissa, exponent)) = text.split_once('e') else {
        return text;
    };
    let mut mantissa = mantissa.to_string();
    if mantissa.contains('.') {
        while mantissa.ends_with('0') {
            mantissa.pop();
        }
        if mantissa.ends_with('.') {
            mantissa.pop();
        }
    }
    format!("{mantissa}e{exponent}")
}

fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn json_number(value: f64) -> String {
    if value.is_finite() {
        format!("{value}")
    } else {
        "null".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(source: &str) -> f64 {
        evaluate(source).unwrap()
    }

    #[test]
    fn rejects_literals_that_do_not_fit_an_f64() {
        assert!(evaluate("1e400").is_err());
        assert!(evaluate("-1e400").is_err());
        assert!(evaluate(&format!("0x{}", "f".repeat(300))).is_err());
        assert_eq!(eval("1e308"), 1e308);
    }

    #[test]
    fn precedence_and_parentheses() {
        assert_eq!(eval("2 + 3 * 4"), 14.0);
        assert_eq!(eval("(2 + 3) * 4"), 20.0);
        assert_eq!(eval("10 - 4 - 3"), 3.0);
        assert_eq!(eval("10 % 4"), 2.0);
    }

    #[test]
    fn power_is_right_associative_and_binds_above_unary_minus() {
        assert_eq!(eval("2^3^2"), 512.0);
        assert_eq!(eval("-2^2"), -4.0);
        assert_eq!(eval("2^-3"), 0.125);
    }

    #[test]
    fn numbers_and_separators() {
        assert_eq!(eval("1_000 / 4"), 250.0);
        assert_eq!(eval("1e3 + .5"), 1000.5);
        assert_eq!(eval("1e1_0"), 10_000_000_000.0);
    }

    #[test]
    fn base_literals() {
        assert_eq!(eval("0xff"), 255.0);
        assert_eq!(eval("0XFF"), 255.0);
        assert_eq!(eval("0o17"), 15.0);
        assert_eq!(eval("0b1010"), 10.0);
        assert_eq!(eval("0xff_ff"), 65_535.0);
        assert_eq!(eval("0b1_0 + 1"), 3.0);
        assert_eq!(eval("0x0"), 0.0);
        for source in ["0x", "0b", "0o", "0x_1", "0x1_"] {
            assert!(evaluate(source).is_err(), "accepted {source}");
        }
    }

    #[test]
    fn double_star_is_exponentiation() {
        assert_eq!(eval("2**10"), 1024.0);
        assert_eq!(eval("2**3**2"), 512.0);
    }

    #[test]
    fn rejects_misplaced_numeric_separators() {
        for source in ["1__0", "1_", "1_.0", "1._0", "1e_2", "1e2_", "1e2__3"] {
            assert!(evaluate(source).is_err(), "accepted {source}");
        }
    }

    #[test]
    fn rejects_excessive_recursion() {
        let unary = format!("{}1", "-".repeat(MAX_NESTING + 1));
        let parentheses = format!(
            "{}1{}",
            "(".repeat(MAX_NESTING + 1),
            ")".repeat(MAX_NESTING + 1)
        );
        let powers = format!("1{}", "^1".repeat(MAX_NESTING + 1));
        for source in [unary, parentheses, powers] {
            let error = evaluate(&source).unwrap_err();
            assert!(error.msg.contains("nesting exceeds"));
        }
    }

    #[test]
    fn functions_and_constants() {
        assert_eq!(eval("sqrt(9) + min(1, 2)"), 4.0);
        assert_eq!(eval("max(2, 5) - abs(-3)"), 2.0);
        assert!((eval("pi") - std::f64::consts::PI).abs() < 1e-15);
        assert_eq!(eval("pow(2, 10)"), 1024.0);
        assert_eq!(eval("hypot(3, 4)"), 5.0);
    }

    #[test]
    fn sign_of_zero_is_zero() {
        assert_eq!(eval("sign(0)"), 0.0);
        assert_eq!(eval("sign(-0)"), 0.0);
        assert_eq!(eval("sign(5)"), 1.0);
        assert_eq!(eval("sign(-5)"), -1.0);
        assert!(eval("sign(0/0)").is_nan());
    }

    #[test]
    fn min_and_max_take_any_number_of_arguments() {
        assert_eq!(eval("min(4, 1, 9, 2)"), 1.0);
        assert_eq!(eval("max(4, 1, 9, 2)"), 9.0);
        assert_eq!(eval("min(3)"), 3.0);
        for source in ["min()", "max()"] {
            assert!(evaluate(source).is_err(), "accepted {source}");
        }
    }

    #[test]
    fn integer_helpers() {
        assert_eq!(eval("gcd(48, 18)"), 6.0);
        assert_eq!(eval("gcd(-48, 18)"), 6.0);
        assert_eq!(eval("lcm(4, 6)"), 12.0);
        assert_eq!(eval("lcm(0, 6)"), 0.0);
        assert_eq!(eval("fact(0)"), 1.0);
        assert_eq!(eval("fact(10)"), 3_628_800.0);
        assert!(evaluate("fact(171)").is_err());
        assert!(evaluate("gcd(1.5, 2)").is_err());
    }

    #[test]
    fn bitwise_helpers_use_integers() {
        assert_eq!(eval("band(12, 10)"), 8.0);
        assert_eq!(eval("bor(12, 10)"), 14.0);
        assert_eq!(eval("bxor(12, 10)"), 6.0);
        assert_eq!(eval("bnot(0)"), -1.0);
        assert_eq!(eval("shl(1, 10)"), 1024.0);
        assert_eq!(eval("shr(8, 1)"), 4.0);
        assert!(evaluate("band(1.5, 2)").is_err());
        assert!(evaluate("shl(1, 64)").is_err());
    }

    #[test]
    fn errors_point_at_the_problem() {
        let err = evaluate("1 +").unwrap_err();
        assert_eq!(
            err.message("1 +"),
            "unexpected end of expression at column 4"
        );

        let err = evaluate("2foo").unwrap_err();
        assert_eq!(
            err.message("2foo"),
            "unexpected identifier `foo` at column 2"
        );

        let err = evaluate("nope(1)").unwrap_err();
        assert_eq!(
            err.message("nope(1)"),
            "unknown function `nope` at column 1"
        );

        let err = evaluate("sqrt(1, 2)").unwrap_err();
        assert_eq!(
            err.message("sqrt(1, 2)"),
            "`sqrt` takes 1 argument, got 2 at column 1"
        );
    }

    #[test]
    fn formatting_removes_float_noise() {
        assert_eq!(format_number(0.1 + 0.2, 12), "0.3");
        assert_eq!(format_number(1.0 / 3.0, 12), "0.333333333333");
        assert_eq!(format_number(2.0 / 3.0, 2), "0.67");
        assert_eq!(format_number(14.0, 12), "14");
        assert_eq!(format_number(-0.0, 12), "0");
        assert_eq!(format_number(1e20, 12), "1e20");
        assert_eq!(format_number(1e-7, 12), "1e-7");
    }

    #[test]
    fn json_escapes_special_characters() {
        assert_eq!(json_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
        assert_eq!(json_number(f64::INFINITY), "null");
    }

    #[test]
    fn base_output_formats_integers() {
        assert_eq!(format_integer(255.0, 16).unwrap(), "0xff");
        assert_eq!(format_integer(-255.0, 16).unwrap(), "-0xff");
        assert_eq!(format_integer(5.0, 2).unwrap(), "0b101");
        assert_eq!(format_integer(15.0, 8).unwrap(), "0o17");
        assert_eq!(format_integer(35.0, 36).unwrap(), "z");
        assert_eq!(format_integer(255.0, 10).unwrap(), "255");
        assert_eq!(format_integer(0.0, 16).unwrap(), "0");
        assert!(format_integer(1.5, 16).is_err());
        assert!(format_integer(f64::INFINITY, 16).is_err());
        assert!(format_integer(1e20, 16).is_err());
    }
}
