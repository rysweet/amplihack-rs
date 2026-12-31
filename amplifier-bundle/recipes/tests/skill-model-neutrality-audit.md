# Skill model neutrality

## Contextual references and policy

The computer-scientist quiz's GPT-3/4 historical research rubric is retained via
an exact path-and-line exception with a documented reason. Appending execution
instructions or moving that line to another file fails the regression cases.
The same reviewed line in its documentation mirror is permitted.

The poet skill's sonnet and haiku terminology describes poetic forms and is
retained. Generic GPT/Claude/LLaMA examples in the computer-scientist skill and
GPT progression/Gato in the futurist quiz describe research. GEMINI.md denotes
a provider-specific instruction filename. None selects the skill execution model.

Provider examples retain API fields and provider-specific setup, with clearly
marked model placeholders. Azure deployment names are distinguished from model
IDs. Standalone C# examples read AGENT_MODEL and reject absent, empty, whitespace-only,
and angle-bracket placeholder values before constructing clients; valid values
are trimmed;
the standalone Copilot TypeScript example inherits its runtime default.
The detector permits additional reviewed historical or provider API identifiers
through narrow exact-line exceptions with reasons; it does not exclude whole
files. A synthetic provider API exception is exercised by its regression cases.
This is a static guard for known model families, not a semantic proof for every
possible future model name; new names/context require review and detector updates.

## Reviewed skill inventory

The neutrality guard expects the 114 skill paths below. It compares them
with canonical definitions and scans supporting files and documentation
mirrors for execution model selection. The Mirror column identifies
reviewed copies of SKILL.md.

| Skill path | Audit | Mirror |
| --- | --- | --- |
| agent-generator-tutor | Pass | No |
| agentic-workflow-first | Pass | No |
| amplihack-expert | Pass | No |
| anthropologist-analyst | Pass | Yes |
| aspire | Pass | No |
| authenticated-web-scraper | Pass | No |
| auto-drive-to-merge | Pass | Yes |
| azure-admin | Pass | Yes |
| azure-devops | Pass | No |
| biologist-analyst | Pass | Yes |
| cascade-workflow | Pass | Yes |
| chemist-analyst | Pass | Yes |
| claude-agent-sdk | Pass | Yes |
| claude-profile-rotation | Pass | No |
| code-atlas | Pass | No |
| code-philosophy | Pass | No |
| computer-scientist-analyst | Pass | Yes |
| consensus-voting | Pass | Yes |
| context-management | Pass | No |
| crusty-old-engineer | Pass | Yes |
| cybersecurity-analyst | Pass | Yes |
| debate-workflow | Pass | Yes |
| default-workflow | Pass | Yes |
| dependency-resolver | Pass | No |
| design-patterns-expert | Pass | Yes |
| dev-orchestrator | Pass | No |
| development/setting-up-projects | Pass | Yes |
| documentation-writing | Pass | Yes |
| docx | Pass | Yes |
| dotnet-exception-handling | Pass | No |
| dotnet-install | Pass | No |
| dotnet10-pack-tool | Pass | No |
| dynamic-debugger | Pass | Yes |
| economist-analyst | Pass | Yes |
| email-drafter | Pass | Yes |
| engineer-analyst | Pass | Yes |
| environmentalist-analyst | Pass | Yes |
| epidemiologist-analyst | Pass | Yes |
| ethicist-analyst | Pass | Yes |
| eval-recipes-runner | Pass | Yes |
| fleet | Pass | No |
| fleet-copilot | Pass | No |
| futurist-analyst | Pass | Yes |
| gh-aw-adoption | Pass | No |
| gh-work-report | Pass | No |
| gherkin-expert | Pass | Yes |
| github | Pass | No |
| github-copilot-cli | Pass | No |
| github-copilot-sdk | Pass | No |
| goal-seeking-agent-pattern | Pass | Yes |
| historian-analyst | Pass | Yes |
| indigenous-leader-analyst | Pass | Yes |
| investigation-workflow | Pass | Yes |
| journalist-analyst | Pass | Yes |
| journalistic-writing-style | Pass | No |
| lawyer-analyst | Pass | Yes |
| learning-path-builder | Pass | Yes |
| lsp-setup | Pass | No |
| markitdown | Pass | No |
| mcp-manager | Pass | Yes |
| meeting-synthesizer | Pass | Yes |
| merge-ready | Pass | No |
| mermaid-diagram-generator | Pass | Yes |
| meta-cognitive/analyzing-deeply | Pass | Yes |
| microsoft-agent-framework | Pass | Yes |
| migrate | Pass | No |
| model-evaluation-benchmark | Pass | Yes |
| module-spec-generator | Pass | Yes |
| multi-repo | Pass | No |
| multitask | Pass | No |
| n-version-workflow | Pass | Yes |
| novelist-analyst | Pass | Yes |
| npe-hunting-workflow | Pass | No |
| oxidizer-workflow | Pass | No |
| pdf | Pass | Yes |
| philosopher-analyst | Pass | Yes |
| physicist-analyst | Pass | Yes |
| pm-architect | Pass | Yes |
| poet-analyst | Pass | Yes |
| political-scientist-analyst | Pass | Yes |
| pptx | Pass | Yes |
| pr-guide | Pass | No |
| pre-commit-manager | Pass | No |
| property-based-testing | Pass | No |
| psychologist-analyst | Pass | Yes |
| qa-team | Pass | Yes |
| quality/reviewing-code | Pass | Yes |
| quality-audit | Pass | Yes |
| repository-oom-audit | Pass | No |
| research/researching-topics | Pass | Yes |
| self-improving-agent-builder | Pass | No |
| session-learning | Pass | No |
| session-replay | Pass | No |
| session-to-agent | Pass | No |
| shadow-testing | Pass | No |
| signal | Pass | No |
| signal-setup | Pass | No |
| silent-degradation-audit | Pass | No |
| skill-and-agents-directory | Pass | No |
| skill-builder | Pass | Yes |
| smart-test | Pass | No |
| sociologist-analyst | Pass | Yes |
| socratic-review | Pass | No |
| statler-waldorf | Pass | No |
| storytelling-synthesizer | Pass | Yes |
| supervise-agent-sessions | Pass | No |
| supply-chain-audit | Pass | No |
| test-gap-analyzer | Pass | Yes |
| tla-plus-expert | Pass | Yes |
| transcript-viewer | Pass | Yes |
| urban-planner-analyst | Pass | Yes |
| verus-expert | Pass | Yes |
| work-iq | Pass | No |
| xlsx | Pass | Yes |
