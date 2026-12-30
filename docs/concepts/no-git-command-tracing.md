---
title: "Why a Recipe Run Does Not Trace Git Commands"
description: "Why recipe runs dropped Git command tracing and where to find recordings from older releases."
review_schedule: quarterly
owner: rysweet
doc_type: explanation
related:
  - ../reference/recipe-checkout-isolation.md
  - ../reference/recipe-runner-logging.md
  - ./recipe-runner-architecture.md
  - ../howto/run-a-recipe.md
---

# Why a Recipe Run Does Not Trace Git Commands

A recipe run starts no Git tracer and needs no `ptrace` privilege. The CLI
uses the runner's exit and report to determine the outcome. A step can run
`git clone` or `git ls-remote` outside a repository without a separate
observer trying to identify an index for the command.

A tracing failure or a command outside a repository should not stop a run. A journal of command arguments could expose sensitive data without preventing writes or protecting its records from changes by the same user.

## Where Git runs

A shared index can mix unrelated writes. Text that
names a checkout does not select it. The runner works in the [named
checkout](../reference/recipe-checkout-isolation.md), where the workflow
uses a task or pull request worktree. The CLI clears inherited repository
routing and [Git trace variables](../reference/recipe-runner-logging.md#caller-git-trace-variables-are-cleared).
User and system Git configuration still apply.

## Older recordings

Releases 1.2.163 through 1.2.167 could leave recordings in run folders.
See [run directories from earlier releases](../reference/recipe-runner-logging.md#run-directories-from-earlier-releases)
for the files to review and remove.
