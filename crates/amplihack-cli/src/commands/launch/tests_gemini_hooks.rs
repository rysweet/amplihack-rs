//! Issue #3819: amplihack's hook table as Gemini CLI settings.

use super::*;
use std::fs;

fn commands(block: &Map<String, Value>, event: &str) -> Vec<String> {
    block[event]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|group| group["hooks"].as_array().unwrap().iter())
        .map(|hook| hook["command"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn each_hook_with_a_gemini_event_is_registered_under_it() {
    let block = hooks_block(Path::new("/opt/amplihack/amplihack-hooks"));
    let events: Vec<&str> = block.keys().map(String::as_str).collect();
    let mut sorted = events.clone();
    sorted.sort_unstable();
    assert_eq!(
        sorted,
        [
            "AfterAgent",
            "AfterTool",
            "BeforeAgent",
            "BeforeTool",
            "PreCompress",
            "SessionEnd",
            "SessionStart"
        ]
    );
    assert_eq!(
        commands(&block, "BeforeTool"),
        ["env AMPLIHACK_HOOK_PROTOCOL=gemini \"/opt/amplihack/amplihack-hooks\" pre-tool-use"]
    );
    // The routing reminder still comes before the prompt hook.
    let before_agent = commands(&block, "BeforeAgent");
    assert!(before_agent[0].ends_with(" workflow-classification-reminder"));
    assert!(before_agent[1].ends_with(" user-prompt-submit"));
    // Only the foreground stop check; the resume hook has no equivalent.
    assert_eq!(commands(&block, "AfterAgent").len(), 1);
    assert!(commands(&block, "AfterAgent")[0].ends_with(" stop"));
}

#[test]
fn timeouts_are_milliseconds_and_tool_matchers_are_kept() {
    let block = hooks_block(Path::new("/x/amplihack-hooks"));
    assert_eq!(block["SessionStart"][0]["hooks"][0]["timeout"], 10_000);
    assert_eq!(block["BeforeTool"][0]["matcher"], "*");
    assert!(block["BeforeTool"][0]["hooks"][0].get("timeout").is_none());
}

#[test]
fn the_background_resume_hooks_have_no_equivalent() {
    let missing: Vec<(&str, &str)> = without_equivalent()
        .iter()
        .map(|hook| (hook.event, hook.subcommand))
        .collect();
    assert_eq!(
        missing,
        [("StopFailure", "limit-resume"), ("Stop", "move-resume")]
    );
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

#[test]
fn the_hooks_are_left_out_where_they_cannot_or_should_not_run() {
    assert_eq!(not_wanted(&strings(&["-p", "x"]), None), None);
    assert_eq!(
        not_wanted(&strings(&["-p", "x"]), Some(OsStr::new("false"))),
        None
    );
    // A configuration subcommand works on the user's own folder, quietly.
    assert_eq!(
        not_wanted(&strings(&["extensions", "install", "x"]), None),
        Some(None)
    );
    for (args, env) in [
        (&["-e", "mine", "-p", "x"][..], None),
        (&["--extensions=none"][..], None),
        (&["--sandbox"][..], None),
        (&["-p", "x"][..], Some(OsStr::new("docker"))),
    ] {
        assert!(
            matches!(not_wanted(&strings(args), env), Some(Some(_))),
            "{args:?}"
        );
    }
    // Text after `--` is a query, not a flag.
    assert_eq!(not_wanted(&strings(&["--", "-e"]), None), None);
}

#[test]
fn a_nested_launch_links_to_the_user_home_not_the_outer_private_one() {
    let some = |s: &str| Some(OsString::from(s));
    let outer = "/h/.amplihack/runtime/gemini-home-12-abc";
    assert_eq!(
        source_home(some(outer), some("/h"), some("/other")),
        Some("/h".into())
    );
    assert_eq!(
        source_home(some(outer), None, some("/h")),
        Some("/h".into())
    );
    assert_eq!(
        source_home(some("/mine"), some("/h"), some("/h")),
        Some("/mine".into())
    );
    assert_eq!(source_home(some(""), None, some("/h")), Some("/h".into()));
    assert_eq!(
        source_home(None, some("/stale"), some("/h")),
        Some("/h".into())
    );
}

#[cfg(unix)]
fn private_home(user: &Path, runtime: &Path, name: &str) -> PathBuf {
    let root = runtime.join(name);
    fs::create_dir_all(&root).unwrap();
    fill(&root, user, Path::new("/x/amplihack-hooks")).unwrap();
    root
}

#[cfg(unix)]
#[test]
fn the_private_home_links_the_user_entries_and_adds_one_extension() {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("user");
    fs::create_dir_all(user.join(".gemini/extensions/theirs")).unwrap();
    fs::write(user.join(".gemini/settings.json"), "{}").unwrap();
    let root = private_home(&user, dir.path(), "gemini-home-1-a");
    let settings = root.join(".gemini/settings.json");
    assert_eq!(
        fs::read_link(&settings).unwrap(),
        user.join(".gemini/settings.json")
    );
    assert!(root.join(".gemini/extensions/theirs").is_dir());
    let hooks = root.join(".gemini/extensions/amplihack-launch-hooks/hooks/hooks.json");
    let hooks: Value = serde_json::from_str(&fs::read_to_string(hooks).unwrap()).unwrap();
    assert!(hooks["hooks"]["BeforeTool"].is_array());
    // A write through the link reaches the user's file.
    fs::write(&settings, "{\"a\":1}").unwrap();
    finish(&root);
    assert!(!root.exists());
    assert_eq!(
        fs::read_to_string(user.join(".gemini/settings.json")).unwrap(),
        "{\"a\":1}"
    );
    assert!(user.join(".gemini/extensions/theirs").is_dir());
    assert!(
        !user
            .join(".gemini/extensions/amplihack-launch-hooks")
            .exists()
    );
}

#[cfg(unix)]
#[test]
fn files_gemini_replaced_or_made_go_back_and_the_later_write_wins() {
    use std::time::{Duration, SystemTime};
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("user");
    let theirs = user.join(".gemini");
    fs::create_dir_all(&theirs).unwrap();
    fs::write(theirs.join("state.json"), "old").unwrap();
    fs::write(theirs.join("projects.json"), "old").unwrap();
    let root = private_home(&user, dir.path(), "gemini-home-1-a");
    let ours = root.join(".gemini");
    for (name, age) in [("state.json", 0), ("projects.json", 60)] {
        fs::write(ours.join("new.part"), "session").unwrap();
        fs::rename(ours.join("new.part"), ours.join(name)).unwrap();
        let file = fs::File::options()
            .write(true)
            .open(ours.join(name))
            .unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(5) - Duration::from_secs(age))
            .unwrap();
    }
    fs::create_dir_all(ours.join("tmp/work/chats")).unwrap();
    fs::write(ours.join("tmp/work/chats/session.json"), "chat").unwrap();
    fs::write(ours.join("projects.json.x.tmp"), "half").unwrap();
    finish(&root);
    let read = |name: &str| fs::read_to_string(theirs.join(name)).unwrap();
    assert_eq!(read("state.json"), "session");
    assert_eq!(
        read("projects.json"),
        "old",
        "a later write by another session stays"
    );
    assert_eq!(read("tmp/work/chats/session.json"), "chat");
    assert!(!theirs.join("projects.json.x.tmp").exists());
}

#[cfg(unix)]
#[test]
fn a_launch_that_saved_nothing_makes_no_gemini_folder() {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("user");
    fs::create_dir_all(&user).unwrap();
    let root = private_home(&user, dir.path(), "gemini-home-1-a");
    finish(&root);
    assert!(!root.exists());
    assert!(!user.join(".gemini").exists());
}

#[cfg(unix)]
#[test]
fn the_home_of_a_killed_launcher_is_finished_and_a_live_one_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("user");
    fs::create_dir_all(&user).unwrap();
    // Above the largest process id Linux or macOS hands out.
    let dead = private_home(&user, dir.path(), "gemini-home-2147483646-a");
    fs::write(dead.join(".gemini/state.json"), "left").unwrap();
    let live = private_home(
        &user,
        dir.path(),
        &format!("gemini-home-{}-a", std::process::id()),
    );
    sweep(dir.path());
    assert!(!dead.exists());
    assert!(live.exists());
    assert_eq!(
        fs::read_to_string(user.join(".gemini/state.json")).unwrap(),
        "left"
    );
}

/// A launcher killed with SIGKILL can leave its Gemini running. Its home is
/// kept while that process lives, and finished once it has gone.
#[cfg(unix)]
#[test]
fn the_home_of_a_killed_launcher_is_kept_while_its_gemini_runs() {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("user");
    fs::create_dir_all(&user).unwrap();
    let home = private_home(&user, dir.path(), "gemini-home-2147483646-a");
    let mut gemini = std::process::Command::new("sleep")
        .arg("600")
        .spawn()
        .unwrap();
    record_child(&home, gemini.id()).unwrap();
    sweep(dir.path());
    let kept = home.exists();
    if kept {
        fs::write(home.join(".gemini/state.json"), "saved after the sweep").unwrap();
    }
    gemini.kill().unwrap();
    gemini.wait().unwrap();
    assert!(kept, "the home of a running Gemini was removed");
    sweep(dir.path());
    assert!(!home.exists());
    assert_eq!(
        fs::read_to_string(user.join(".gemini/state.json")).unwrap(),
        "saved after the sweep"
    );
}

/// A process id that now names another process does not keep a home.
#[cfg(target_os = "linux")]
#[test]
fn a_reused_process_id_does_not_keep_the_home() {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("user");
    fs::create_dir_all(&user).unwrap();
    let home = private_home(&user, dir.path(), "gemini-home-2147483646-a");
    // This test's own process, with a start time it did not have.
    fs::write(home.join(CHILD_FILE), format!("{} 1\n", std::process::id())).unwrap();
    sweep(dir.path());
    assert!(!home.exists());
}
