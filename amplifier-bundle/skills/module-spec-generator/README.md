# Claude Code Skills for Amplihack

Claude Code Skills extend amplihack's capabilities across coding, creative work, knowledge management, and document processing.

## 📚 About Claude Code Skills

Claude Code Skills are modular, reusable capabilities that extend Claude's functionality. They consist of folders containing a `SKILL.md` file with YAML frontmatter and Markdown instructions, along with optional supporting scripts and resources.

**Key Benefits:**

- **Token Efficient**: Skills load on-demand, consuming minimal tokens until needed
- **Philosophy Aligned**: All skills follow amplihack's ruthless simplicity and modular design
- **Portable**: Work across Claude.ai, API, and Claude Code environments
- **Self-Contained**: Each skill is independently usable and testable

## 🎯 Skills by task

| Skill | Purpose |
| --- | --- |
| **module-spec-generator** | Generate brick module specifications |
| **email-drafter** | Draft formal, casual or technical email |
| **meeting-synthesizer** | Extract action items and decisions from meetings |
| **test-gap-analyzer** | Identify untested functions and coverage gaps |
| **mermaid-diagram-generator** | Convert descriptions to Mermaid diagrams |
| **storytelling-synthesizer** | Turn technical work into narratives |
| **learning-path-builder** | Create personalized technology learning paths |

### Office Document Skills

Anthropic's office document skills integrated into amplihack for comprehensive document processing capabilities.

| Skill    | Status     | Description                                                  | Documentation            |
| -------- | ---------- | ------------------------------------------------------------ | ------------------------ |
| **pdf**  | Integrated | Comprehensive PDF manipulation - extract, create, merge, OCR | [README](../pdf/README.md)  |
| **xlsx** | Integrated | Excel spreadsheet manipulation with formulas and charts      | [README](../xlsx/README.md) |
| **docx** | Integrated | Word document processing with tracked changes                | [README](../docx/README.md) |
| **pptx** | Integrated | PowerPoint presentation generation                           | [README](../pptx/README.md) |

## 📖 Evaluation Criteria

Evaluate a proposed skill on six criteria:

1. **Ruthless Simplicity** (1-5): Single clear purpose, minimal dependencies
2. **Modular Design** (1-5): Self-contained, clear interfaces (bricks & studs)
3. **Zero-BS Implementation** (1-5): Actually works, no stubs
4. **Reusability** (1-5): Useful across multiple contexts
5. **Maintenance Burden** (1-5, lower is better): Stable dependencies
6. **User Value** (1-5): Solves frequent pain points, measurable time savings

**Priority Score Formula:**

```
Priority = (Simplicity * 2) + (Modular * 2) + (Zero-BS * 1.5) +
           (Reusability * 1.5) + ((6 - Maintenance) * 1) + (User Value * 2.5)
Max Score: 52.5 points
```

## 🔍 Using Skills

Skills are automatically discovered from:

- User settings: `~/.config/claude/skills/`
- Project settings: `~/.amplihack/.claude/skills/`
- Plugin-provided skills
- Built-in skills

### Invoking Skills

```
Claude, use module-spec-generator to specify the session module.

Claude, analyze test coverage using test-gap-analyzer.

Claude, generate a Mermaid diagram for this workflow using mermaid-diagram-generator.

Claude, extract all tables from sales_report.pdf to Excel using the pdf skill.
```

### Managing Skills

```bash
/agents                # List available agents and skills
/reload-skills         # Reload after modifications
```

## 🏗️ Skill Structure

Each skill follows this structure:

```
skill-name/
├── SKILL.md           # Required: YAML frontmatter + instructions
├── README.md          # Optional: User-facing documentation
├── DEPENDENCIES.md    # Optional: Dependency documentation (Office skills)
├── examples/          # Optional: Example usage
└── tests/             # Optional: Validation tests
```

### SKILL.md Format

```yaml
---
name: skill-name
description: |
  Clear description of what this skill does and when Claude should use it.
  Include both the capability AND the usage context.
---

# Skill Instructions

Detailed instructions for Claude on how to use this skill...

## Examples
Concrete examples with input/output...
```

## 📊 Quality Standards

Check each skill against these quality standards:

- ✅ **Complete Documentation**: SKILL.md with YAML frontmatter
- ✅ **Clear Examples**: Real-world usage demonstrations
- ✅ **Philosophy Aligned**: Ruthless simplicity, modular design, zero-BS
- ✅ **Tested**: Quality review completed
- ✅ **Production Ready**: No stubs, TODOs, or placeholders

## 🚀 Office Skills Quick Start

### 1. Choose Your Skill

Identify which document type you need to work with:

- PDF files → Use `pdf` skill
- Excel files (.xlsx) → Use `xlsx` skill
- Word documents (.docx) → Use `docx` skill
- PowerPoint slides (.pptx) → Use `pptx` skill

### 2. Install Dependencies

Each skill has different dependencies. See skill-specific DEPENDENCIES.md:

```bash
# For PDF skill
pip install pypdf pdfplumber reportlab pandas

# Optional OCR support
pip install pytesseract pdf2image
brew install tesseract poppler  # macOS
```

### 3. Verify Installation

Run the checks in the skill’s `DEPENDENCIES.md` for each package and command you need.

### 4. Use in Claude Code

Simply mention the task in conversation:

```
User: Extract all tables from sales_report.pdf to Excel
Claude: [Uses PDF skill to extract and convert tables]

User: Create a professional PDF report with our Q4 data
Claude: [Uses PDF skill to generate formatted report]
```

## Office Skills Architecture

### Directory Structure

```
.claude/skills/
├── common/                      # Shared infrastructure for Office skills
│   ├── README.md
│   ├── dependencies.txt         # Shared dependencies
│   ├── ooxml/                   # OOXML scripts (docx + pptx)
│   └── verification/            # Dependency verification
├── pdf/                         # PDF skill
│   ├── SKILL.md                 # Official skill definition
│   ├── README.md                # Integration notes
│   ├── DEPENDENCIES.md          # Dependency documentation
│   └── examples/
├── email-drafter/               # Core skill example
└── ... (other skills)
```

### Design Principles

Each skill follows amplihack's brick philosophy:

1. **Self-contained**: All skill code in its directory
2. **Clear contract**: Well-defined inputs and outputs
3. **Regeneratable**: Can be rebuilt from specification
4. **Independent**: No cross-skill dependencies
5. **Graceful degradation**: Optional features skip cleanly

## Philosophy Compliance

Skills integration follows amplihack's core principles:

### Ruthless Simplicity

- Use established libraries, no custom parsers
- Minimal abstractions
- Direct, straightforward implementations

### Modular Design

- Each skill is an independent brick
- Clear public contracts (SKILL.md)
- No implicit dependencies

### Zero-BS Implementation

- No stubs or placeholders
- All code works or degrades gracefully
- No fake implementations

### Explicit Over Implicit

- All dependencies documented
- No automatic installation
- Clear error messages with solutions

### Regeneratable

- Each skill can be rebuilt from SKILL.md
- Documentation is specification
- Tests verify contracts

## 🤝 Contributing

When adding new skills:

1. Create GitHub issue with evaluation scores
2. Implement in separate worktree/branch
3. Follow naming: `feat/issue-{number}-{skill-name}`
4. Create PR with comprehensive description
5. Link to research and evaluation docs
6. Ensure quality review completed

## 📚 Related Documentation

- [CLAUDE.md](../../CLAUDE.md) - Project overview and agent system
- [PHILOSOPHY.md](../context/PHILOSOPHY.md) - Ruthless simplicity principles
- [PATTERNS.md](../context/PATTERNS.md) - Reusable solution patterns
- [Agent Catalog](../agents/CATALOG.md) - Specialized agents

## License

The Office skills are provided by Anthropic under their proprietary license. See individual SKILL.md files and Anthropic's LICENSE.txt for complete terms.

The amplihack integration code and core skills follow the amplihack project license.

---

🤖 Skills documentation maintained as part of amplihack project
