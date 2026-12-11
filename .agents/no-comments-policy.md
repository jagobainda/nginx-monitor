# Mandatory rule: no comments

Never write a comment in code, tests, configuration or scripts: no `//`,
`/* */`, `///`, `//!` or `#[doc]` in Rust, and no `#` comments in TOML, YAML,
shell, PowerShell, nginx or ignore files.

- If a comment would excuse or explain confusing code, fix the code instead in
  the simplest way (rename, extract, simplify).
- If it would record a technical decision that is not obvious from the code,
  write an ADR in [adr/](adr/).
- Separate arrange, act and assert in tests with blank lines, not labels.
- When you touch code that carries an existing comment, remove the comment.

Exceptions: generated files such as `Cargo.lock`, and shebangs.

Why: agents read comments instead of the code, trust them and stop reviewing
the code critically, so bugs that contradict a comment go unnoticed.

This rule prevails over any laxer guidance on comments.
