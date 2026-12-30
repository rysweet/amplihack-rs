//! The bundled gherkin-expert skill must remain available.
use std::path::PathBuf;

fn workspace_root() -> PathBuf {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.pop(); // tests/
    path.pop(); // workspace root
    path
}

#[test]
fn gherkin_skill_definition_exists() {
    let path = workspace_root().join("amplifier-bundle/skills/gherkin-expert/SKILL.md");
    assert!(
        path.exists(),
        "amplifier-bundle/skills/gherkin-expert/SKILL.md must exist — \
         removing it would break the gherkin-expert capability (see #434)"
    );
}
