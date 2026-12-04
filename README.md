# calc

A Rust CLI to evaluate expressions

![calc in a terminal](preview.png)

## Why this exists

Doing arithmetic in a shell usually means `bc`, `awk`, or opening a REPL,
each with its own syntax and output quirks. `calc` takes one expression,
evaluates it with ordinary operator precedence, prints a clean number, and
optionally emits JSON. It is a single small binary with no runtime
dependencies, so it works the same in an interactive shell, a script, or a CI
job.

## How it works

The expression is lexed and parsed directly to a floating-point result, with
no AST or intermediate allocation. Precedence follows standard rules: `^`
(right-associative), then unary `+` and `-`, then `*`, `/`, and `%`, then
binary `+` and `-`, with parentheses to override. Function calls take
comma-separated arguments and constants are identifiers.

Operators are `+ - * / % ^ ** ( )` and functions are `sqrt cbrt abs ln log log2
exp sin cos tan asin acos atan hypot floor ceil round trunc sign pow atan2 min
max gcd lcm fact band bor bxor bnot shl shr`. Constants are `pi`, `e`, and
`tau`.

`%` is the remainder, so the sign follows the dividend, and the integer
functions reject fractional input; shifts accept 0 through 63.

Results use IEEE-754 double precision throughout. Output is rounded to 12
decimal places by default, trailing zeros are removed, and very large or very
small magnitudes switch to scientific notation, so `0.1 + 0.2` prints `0.3`
instead of `0.30000000000000004`. Pass `--precision` to change the number of
decimal places.

With `--json`, a result has `expression`, `value`, and `display`, and a failure
has `expression` and `error`.

Numbers accept decimal, scientific, and `0x`, `0o`, `0b` forms, with `_`
separators between digits, as in `1_000`, `1e-3`, `0xff`, or `1e1_0`. Integer
results can be printed in another base with `--base`, from 2 to 36; bases 2, 8,
and 16 add a prefix so the output can be pasted back in.

`--each` reads one expression per line from stdin and prints one result per
line, which makes batch work possible without a shell loop. Empty lines are
skipped, every line is evaluated even after a failure, and the exit code is 1
if any line failed. With `--json` it emits one object per line.

Non-finite results follow IEEE-754 too: division by zero yields `inf`, and
`sqrt(-1)` yields `nan`. With `--json`, non-finite values are emitted as
`null` while `display` still shows `inf` or `nan`.

## Usage

```text
calc [OPTIONS] <EXPRESSION>...
calc [OPTIONS] -
... | calc [OPTIONS]
... | calc --each

Arguments:
  <EXPRESSION>  Arithmetic expression; multiple arguments are joined with spaces

Options:
  -j, --json            Print a JSON object instead of plain text
  -p, --precision <N>   Decimal places for output, 0-15 [default: 12]
  -b, --base <N>        Print integer results in base 2-36
      --each            Evaluate one expression per stdin line
  -h, --help            Print help
  -V, --version         Print version
```

```bash
calc "2 + 3 * 4"
calc -p 4 "1/3"
calc "sqrt(2) + min(3, 4)"
calc "0xff + 0b1010"
calc --base 16 255
calc "2**10"
printf '1+1\n2*3\n' | calc --each
echo "2^10" | calc --json
```

## Config

**Path:** `~/.config/calc/config.toml`

```toml
precision = 12
```

## Installation

**Requirements:** Rust 1.88+ and `git`.

```bash
cargo install --git https://github.com/batusaribay/calc.git --locked
```

## License

This project is licensed under the [MIT License](LICENSE).
