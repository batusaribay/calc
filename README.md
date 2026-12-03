# calc

A Rust CLI to evaluate arithmetic expressions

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

Results use IEEE-754 double precision throughout. Output is rounded to 12
decimal places by default, trailing zeros are removed, and very large or very
small magnitudes switch to scientific notation, so `0.1 + 0.2` prints `0.3`
instead of `0.30000000000000004`. Pass `--precision` to change the number of
decimal places.

Numbers accept decimal, scientific, and `0x`, `0o`, `0b` forms, with `_`
separators between digits. Integer results can be printed in another base with
`--base`, from 2 to 36; bases 2, 8, and 16 add a prefix so the output can be
pasted back in.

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

Operators are `+ - * / % ^ ** ( )` and functions are `sqrt cbrt abs ln log log2
exp sin cos tan asin acos atan hypot floor ceil round trunc sign pow atan2 min
max gcd lcm fact band bor bxor bnot shl shr`. Constants are `pi`, `e`, and
`tau`. Numbers accept decimal and scientific notation, `0x`, `0o`, `0b`
prefixes, and single `_` separators between digits, as in `1_000`, `1e-3`,
`0xff`, or `1e1_0`.

`min` and `max` take any number of arguments. `gcd`, `lcm`, `fact`, and the
bitwise functions work on 64-bit integers and reject fractional input. Shifts
are limited to 0 through 63.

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

`--json` prints one object per run. A successful result has `expression`,
`value`, and `display`; a failed evaluation has `expression` and `error`.

## Notes

All positional arguments are joined with spaces before evaluation, so
`calc 2 + 3` and `calc "2 + 3"` are equivalent. Use `-` or pipe input to read
the expression from stdin.

`%` is the remainder, not the Euclidean modulus: `-5 % 3` prints `-2`, because
the sign follows the dividend. This matches Rust and C. Use
`(a % b + b) % b` for a non-negative result.

`sign(0)` and `sign(-0)` print `0`. IEEE-754 gives both zeros a sign bit and
`f64::signum` returns `1` or `-1` for them, which is not what the mathematical
sign function means.

Bitwise functions operate on two's complement 64-bit integers. `shr` keeps the
sign, `bnot(0)` prints `-1`, and results outside the precision of a double are
rounded, like every other result.

`--base` only accepts finite integer results in the signed 64-bit range. For
other results it fails rather than silently truncating.

## Config

Optional. Reads `~/.config/calc/config.toml` if present, or
`%APPDATA%\calc\config.toml` on Windows. Flags override the file; defaults
apply otherwise.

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
