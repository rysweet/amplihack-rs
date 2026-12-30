# Kuzu Test Configuration

This pytest pattern applies to upstream Python suites with optional Kuzu
bindings. For the Rust graph layer, see [LadybugDB Code Graph](../concepts/kuzu-code-graph.md).

## Contents

- [How kuzu tests skip gracefully](#how-kuzu-tests-skip-gracefully)
- [Root cause: package shadowing bug](#root-cause-package-shadowing-bug)
- [Related](#related)

---

## How kuzu tests skip gracefully

Place the skip before importing code that depends on Kuzu.

```python
import pytest

pytest.importorskip("kuzu")  # skips entire module if kuzu not installed

from src.amplihack.memory.backends.kuzu_backend import KuzuBackend
```

When `kuzu` is not installed, `pytest.importorskip` raises `Skipped` during
collection, and the entire module is skipped cleanly — no error, no hang.

This is the standard pytest pattern for optional-dependency tests and requires
no environment variables or conftest configuration.

---

## Root cause: package shadowing bug

A test package named `kuzu` can shadow the installed bindings. With pytest’s
prepend import mode, `tests/memory/kuzu/__init__.py` puts `tests/memory/`
on the import path. Then `import kuzu` may load the test package, which has
no `Database` attribute. Keep the test directory out of the package namespace.

## Related

- [LadybugDB Code Graph](../concepts/kuzu-code-graph.md) — Rust-native graph layer in amplihack-rs
- [Resolve LadybugDB Linker Errors](../howto/resolve-kuzu-linker-errors.md) — Troubleshooting LadybugDB builds
- [Ladybug Migration](../howto/ladybug-migration-guide.md) — `kuzu_store` → `ladybug_store` upgrade guide
- [pytest importorskip docs](https://docs.pytest.org/en/stable/reference/pytest.html#pytest.importorskip) — upstream library documentation
- [kuzu Python bindings](https://docs.kuzudb.com/client-apis/python/) — upstream library
