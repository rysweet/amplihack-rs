# GhAwCompiler Reference

`GhAwCompiler` in the `amplihack-workflows` crate validates the frontmatter of
`.github/workflows/*.md` files used by the GitHub Actions Workflow (`gh-aw`)
system.

## Import

```rust
use amplihack_workflows::{Diagnostic, GhAwCompiler, Severity, compile_workflow};
```

## Quick Start

```rust
let content = std::fs::read_to_string(".github/workflows/issue-classifier.md")?;

for d in compile_workflow(&content, "issue-classifier.md") {
    println!("{}", d.format("issue-classifier.md"));
}
```

## `compile_workflow()`

```rust
pub fn compile_workflow(content: &str, filename: &str) -> Vec<Diagnostic>
```

Returns the diagnostics for one workflow file. The list is empty when there is
nothing to report. `filename` does not affect the result; pass it to
`Diagnostic::format` to have it printed.

## `Diagnostic`

```rust
pub struct Diagnostic {
    pub severity: Severity, // Error or Warning
    pub message: String,
    pub line: Option<usize>,
    pub col: Option<usize>,
}
```

## `GhAwCompiler`

```rust
let diagnostics = GhAwCompiler.compile(&content, "my-workflow.md");
```

Equivalent to `compile_workflow()`. The type holds no state.

## Diagnostic Rules

### Frontmatter

The file must start with a `---` block holding a YAML map. A missing block or
invalid YAML is an error, and no further checks run. The `on:` key is read as
the string `"on"`.

### Line and column numbers

Positions are those of the frontmatter block, not of the offending key: line 2,
column 1. Invalid YAML has no column, and a missing block is reported at line 1.

```
[ERROR] my-workflow.md:2:1: Unrecognised frontmatter field 'stirct' (possible typo). Did you mean: 'strict'?
```

### Unknown fields

A field whose Levenshtein distance from a known field is 2 or less is an error,
so that a misspelt security-relevant field such as `strict` is not silently
ignored. Any other unknown field is a warning. The message suggests up to three
known fields within a distance of 3.

### Required fields and types

A missing required field is an error, with a valid-format example. A
`timeout-minutes` value that is not a number is an error. The other fields'
values are not checked.

## Valid Frontmatter Fields

| Field             | Required | Description                        |
| ----------------- | -------- | ---------------------------------- |
| `name`            | Yes      | Workflow display name              |
| `on`              | Yes      | GitHub Actions trigger map         |
| `engine`          | No       | Execution engine                   |
| `description`     | No       | Human-readable description         |
| `timeout-minutes` | No       | Maximum runtime in minutes         |
| `strict`          | No       | Enable strict validation mode      |
| `permissions`     | No       | GitHub token permissions           |
| `concurrency`     | No       | GitHub Actions concurrency setting |
| `imports`         | No       | File imports                       |
| `safe-outputs`    | No       | Safe outputs configuration         |
| `skip-if-match`   | No       | Skip condition                     |
| `tools`           | No       | Tool configurations                |
| `tracker-id`      | No       | External issue tracker reference   |

## See Also

- [Workflow-to-Skills Migration Guide](../WORKFLOW_TO_SKILLS_MIGRATION.md)
