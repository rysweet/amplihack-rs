# PM Architect Default Configuration

This directory contains default configuration for the PM (Project Manager) Architect agent, which orchestrates development workflows and manages project execution.

## Overview

The PM Architect is a specialized agent that acts as a project manager, understanding user preferences and work patterns to provide intelligent project management and workflow orchestration.

## Configuration File

### defaults.yaml

The configuration defines the following defaults.

- **User Profile**: Work style, autonomy preferences, quality emphasis
- **Scope Preferences**: Default to complete implementations
- **Autonomy Settings**: When to proceed vs. when to checkpoint
- **Quality Gates**: Required verification and testing
- **Work Organization**: PR separation strategies, phase management
- **Communication Style**: Polite but firm, specific references
- **Workflow Adherence**: Strict workflow compliance

## Default behavior

1. **Completeness First** - Strong preference for complete implementations
2. **Quality Always** - Quality verification expected by default
3. **High Autonomy** - Proceed independently with architectural checkpoints
4. **Phase Separation** - Keep features/phases in separate PRs
5. **Polite but Firm** - Match polite tone but respect firm boundaries

## Usage

The PM Architect agent automatically loads these defaults when invoked. The configuration informs:

- Default scope selection (complete vs. minimal)
- When to ask for permission vs. proceed autonomously
- Required quality gates and verification steps
- PR organization and phase management strategies
- Communication style and status reporting

## Related Documentation

- **User Preferences**: `~/.amplihack/.claude/context/USER_PREFERENCES.md`
- **Workflow**: `default-workflow` skill/recipe

## Maintenance

- **Version**: 1.0
- **Update Strategy**: Re-analyze monthly to detect pattern evolution

## Philosophy Alignment

This configuration follows amplihack's core principles:

- **Ruthless Simplicity**: Single YAML file, clear structure
- **Data-Driven**: Based on actual usage patterns, not assumptions
- **Zero-BS**: Specify concrete defaults for each decision
- **Modular Design**: Self-contained configuration, clear purpose
