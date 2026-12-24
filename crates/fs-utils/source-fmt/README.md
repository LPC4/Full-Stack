# source-fmt

Formatter for HLL (`.hll`) and RISC-V assembly (`.s`) sources.

```text
cargo fmt-hll                      # format the whole repository in place
cargo fmt-hll --check              # report unformatted files, exit 1 if any
cargo fmt-hll programs/user a.hll  # only these folders or files
```

`cargo fmt-hll` is an alias for `fsc fmt`. There are no options to configure.

Folder walks skip hidden folders, `target`, `out`, `dist`, `results`, `node_modules` and
`fixtures`, plus any `.s` next to an `.hll` of the same name, which is compiler output. A file
named explicitly is always formatted.

## Shared rules

- 4-space indentation, no tabs, no trailing whitespace, one final newline, `\n` line endings.
- At most one blank line in a row.
- Trailing comments sit two spaces after the code and line up with their neighbours.
- Line breaks are the author's: lines are never joined, wrapped or reordered.

## HLL

- Neighbouring imports, constants and multi-line struct-literal fields align their `:=` or `=`.
  A blank line or a comment line starts a new group.
- One blank line around every multi-line item, after the imports, and around `; --- Name ---`
  headers. None directly inside braces.
- No comma at the end of a line in `struct` and `enum` declarations or struct literals: the line
  break separates. Commas stay between entries sharing a line.
- Logical `and`, `or` and `not` become `&&`, `||` and `!`, next to the bitwise `&`, `|` and `~`.
- A wrapped expression is indented one level, a wrapped `if` or `while` condition two.
- `asm` bodies follow the assembly rules.

## Assembly

- Labels and file directives (`.globl`, `.section`, ...) start at column 0; everything else is
  indented.
- Operands align per file. Consecutive uses of one two-operand instruction also align the second
  operand, for register save and restore tables.
- Trailing comments align per file.

## Safety

HLL output is tokenized again and compared with the input. If anything but separators changed,
the file is left untouched and an error is reported.
