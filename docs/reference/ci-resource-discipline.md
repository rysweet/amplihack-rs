# CI Resource Discipline Reference

> [Home](../index.md) > Reference > CI Resource Discipline

CI workflows use explicit concurrency, timeout, matrix, and cache boundaries so
required coverage remains reliable without wasting runner resources.

## Concurrency

Every workflow defines a concurrency group scoped to the workflow, ref, and pull
request when available:

```yaml
concurrency:
  group: ${{ github.workflow }}-${{ github.event.pull_request.number || github.ref }}
  cancel-in-progress: true
```

Release workflows that publish immutable artifacts use `cancel-in-progress:
false`, so a run already in flight is never cancelled part-way through.
`release.yml` declares a single workflow-level group rather than splitting
publish and validation jobs, so its whole lane — `version-bump`, `build`,
`release` — serializes: a second release queues behind the first instead of
cancelling it. See [Auto Release](./ci-pipeline.md#what-this-guarantees) for
why queueing cannot resurrect a superseded commit.

## Timeouts

Jobs do not set `timeout-minutes`, apart from the recipe runner pin check. A job
that a wall clock cancels keeps no step output and looks like a cancelled run, so
slow jobs are measured and fixed instead. GitHub's six-hour ceiling still ends a
hung job.

## Matrix boundaries

Matrices cover meaningful compatibility dimensions only:

- operating system support promised by the release
- Rust stable toolchain used by the project
- feature flags that change behavior materially
- provider simulation scenarios that exercise distinct contracts

Provider behavior is tested with deterministic simulation instead of live
GitHub/Azure DevOps matrix jobs.

## Cache boundaries

Caches are keyed by dependency lockfiles, toolchain, operating system, and target
where relevant. Cache restore is an optimization only; CI must pass from a cold
cache.

Rust build caches exclude workflow runtime output, provider fixture output, logs,
and generated simulation artifacts.

## Required coverage

CI keeps required coverage while reducing avoidable resource use:

| Surface | Required validation |
| --- | --- |
| Provider domain logic | Rust unit tests in `amplihack-workflows`. |
| CLI provider adapters | Adapter tests with fake command runners. |
| Recipe behavior | Deterministic recipe simulations. |
| Runtime isolation | Tests or simulation proving runtime output stays outside commit worktrees. |
| Terminal state | Unit tests plus representative recipe simulation paths. |
| Documentation | Link and markdown checks used by the docs workflow. |

## Repository workflow mapping

The contract applies to the workflow files as follows:

| Workflow file | Jobs | Resource discipline |
| --- | --- | --- |
| `.github/workflows/ci.yml` | `check`, `test`, `install-smoke`, `cross-compile`, `sccache-prune`, `release` | Required jobs [select steps by changed files](ci-pipeline.md#work-by-changed-files). Concurrency by workflow, event and ref, cache keys scoped by target, and `cache-targets: false` for workspace tests. |
| `.github/workflows/docs.yml` | `build`, `deploy` | Path filters for documentation, and deploy depends on a successful strict build. |
| `.github/workflows/release.yml` | `version-bump`, `build`, `release`, `sccache-prune` | Publishing is not cancellable and the matrix is bounded to release targets. |
| `.github/workflows/publish-snapshot.yml` | `cross-compile`, `release` | Pushes select Rust sources excluding test-only paths, Cargo manifests, the lockfile and the workflow. The matrix covers snapshot targets. |
| `.github/workflows/atlas.yml` | `build-atlas` | Pushes select `docs/atlas/` and the workflow itself. Artifact retention is explicit. |
| `.github/workflows/invisible-char-scan.yml` | `scan` | Safe base checkout and read-only permissions. |

Provider-neutral workflow tests belong in `.github/workflows/ci.yml` as unit
tests and deterministic simulations. Do not add live GitHub/Azure DevOps matrix
jobs for provider behavior.

## See also

- [Recipe Simulation Reference](workflow-simulation.md)
- [Workflow Runtime Artifacts Reference](workflow-runtime-artifacts.md)
- [Provider-Neutral Workflow API](workflow-provider-contract.md)
