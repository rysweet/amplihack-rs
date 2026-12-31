# Goal Agent Generator

The goal agent generator (`amplihack-agent-generator`) creates specialized
autonomous agents from natural-language goal descriptions. It implements a
four-stage pipeline: analyze → plan → synthesize → assemble.

## Pipeline Architecture

```
Goal Description (natural language)
        │
        ▼
┌──────────────┐
│ PromptAnalyzer│  → GoalDefinition
└──────┬───────┘
       │
       ▼
┌──────────────────┐
│ ObjectivePlanner  │  → ExecutionPlan (phases, dependencies)
└──────┬───────────┘
       │
       ▼
┌──────────────────┐
│ SkillSynthesizer  │  → Vec<SkillDefinition> (content and capabilities)
└──────┬───────────┘
       │
       ▼
┌──────────────────┐
│ AgentAssembler    │  → GoalAgentBundle (ready to package)
└──────┬───────────┘
       │
       ▼
┌──────────────────┐
│ GoalAgentPackager │  → bundle.json on disk
└──────────────────┘
```

## Quick Start

```rust
use amplihack_agent_generator::{
    PromptAnalyzer, ObjectivePlanner, SkillSynthesizer,
    AgentAssembler, GoalAgentPackager,
};

// 1. Analyze the goal
let analyzer = PromptAnalyzer::new();
let goal = analyzer.analyze("Build an agent that monitors GitHub PRs and suggests reviewers based on code expertise")?;

// 2. Plan execution
let planner = ObjectivePlanner::new();
let plan = planner.plan(&goal)?;

// 3. Synthesize required skills
let synthesizer = SkillSynthesizer::new();
let skills = synthesizer.synthesize(&plan)?;

// 4. Assemble the agent
let assembler = AgentAssembler::new();
let bundle = assembler.assemble(&goal, &plan, skills)?;

// 5. Write the bundle
let packager = GoalAgentPackager::new();
let agent_dir = packager.package(&bundle, std::path::Path::new("output"))?;
println!("Agent packaged at: {}", agent_dir.display());
```

## Pipeline Stages

### Stage 1: Prompt Analysis

The `PromptAnalyzer` parses a natural-language goal into a structured
`GoalDefinition`:

```rust
use amplihack_agent_generator::{PromptAnalyzer, GoalDefinition};

let analyzer = PromptAnalyzer::new();
let goal: GoalDefinition = analyzer.analyze(
    "Create a code review agent that checks for security vulnerabilities"
)?;

println!("Goal: {}", goal.goal);
println!("Constraints: {:?}", goal.constraints);
println!("Success criteria: {:?}", goal.success_criteria);
```

### Stage 2: Objective Planning

The `ObjectivePlanner` creates a phased execution plan with dependency
tracking:

```rust
use amplihack_agent_generator::{ObjectivePlanner, ExecutionPlan};

let planner = ObjectivePlanner::new();
let plan: ExecutionPlan = planner.plan(&goal)?;

for phase in &plan.phases {
    println!("{} depends on {:?}", phase.name, phase.dependencies);
}
```

### Stage 3: Skill Synthesis

The `SkillSynthesizer` generates the capabilities the agent needs:

```rust
use amplihack_agent_generator::{SkillSynthesizer, SkillDefinition};

let synthesizer = SkillSynthesizer::new();
let skills: Vec<SkillDefinition> = synthesizer.synthesize(&plan)?;

for skill in &skills {
    println!("Skill: {} ({:?})", skill.name, skill.capabilities);
}
```

### Stage 4: Assembly

The `AgentAssembler` combines all components into a `GoalAgentBundle`:

```rust
use amplihack_agent_generator::{AgentAssembler, GoalAgentBundle};

let assembler = AgentAssembler::new();
let bundle: GoalAgentBundle = assembler.assemble(&goal, &plan, skills)?;

assert!(bundle.is_complete());
println!("Bundle: {} ({} skills)", bundle.name, bundle.skills.len());
```

## Data Types

### GoalDefinition

The analyzer preserves the raw prompt and records the goal, domain,
constraints, success criteria and estimated complexity.

### ExecutionPlan

The planner records phases and their dependencies by name. Goals of
moderate or higher complexity also get an optimization phase.

### SkillDefinition

Each skill includes its content, source path, capabilities, dependencies
and match score.

### GoalAgentBundle

The assembler stores the goal definition, execution plan and skills in
a bundle named for the goal's domain and sets its status to `Ready`.

## Packaging

`GoalAgentPackager::package` creates the requested directory, writes the
serialized bundle to `bundle.json` and returns the directory path. Skill
paths and sub-agent configurations are data in that file. Packaging
does not generate separate scripts or configuration files.

## Related

- [Agent Lifecycle](./agent-lifecycle.md) — How generated agents run
- [Evaluation Framework](./eval-framework.md) — Testing generated agents
- [Domain Agents](./domain-agents.md) — Pre-built specialized agents
