//! Issue #3777: how many inotify instances this user may still open, read
//! before a `move-resume` hook arms its watches.
//!
//! Every waiting `move-resume` hook holds one inotify instance, and the
//! kernel counts instances per user against `fs.inotify.max_user_instances`
//! (128 on many distributions). Once that is used up, every other program
//! of the same user that opens one fails with `EMFILE`. The hook therefore
//! reads the limit and the instances open now, and does not arm when too
//! few are left (see [`super::move_resume::INOTIFY_RESERVE`]).
//!
//! The count is taken from `/proc`: every file descriptor, in every process
//! owned by this process's effective uid, that reads as
//! `anon_inode:inotify`. One instance shared by several descriptors or
//! processes is counted once for each, so the count can be too high, never
//! too low, and the hook errs towards not arming. Processes that end or
//! cannot be read while the count is taken are skipped. Nothing is cached:
//! the count is taken once per hook, before it arms.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// The kernel's per-user limit on inotify instances.
const MAX_USER_INSTANCES: &str = "/proc/sys/fs/inotify/max_user_instances";

/// What `readlink` shows for an inotify descriptor.
const INOTIFY_LINK: &str = "anon_inode:inotify";

/// The instances this user may still open, or `None` when the limit, this
/// process's uid or its own descriptors cannot be read.
pub(crate) fn free_instances() -> Option<u64> {
    let max = fs::read_to_string(MAX_USER_INSTANCES)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    let used = open_instances(Path::new("/proc"))?;
    Some(max.saturating_sub(used))
}

/// The inotify descriptors open in processes under `proc` owned by the
/// owner of `proc/self`. `None` when `proc/self` or its descriptors cannot
/// be read, so a `/proc` that hides them is not read as "none open".
fn open_instances(proc: &Path) -> Option<u64> {
    let uid = fs::metadata(proc.join("self")).ok()?.uid();
    fs::read_dir(proc.join("self").join("fd")).ok()?;
    let mut used = 0u64;
    for entry in fs::read_dir(proc).ok()?.flatten() {
        let name = entry.file_name();
        if !name
            .to_str()
            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        if entry.metadata().map(|m| m.uid()).ok() != Some(uid) {
            continue;
        }
        let Ok(fds) = fs::read_dir(entry.path().join("fd")) else {
            continue;
        };
        used += fds
            .flatten()
            .filter(|fd| fs::read_link(fd.path()).is_ok_and(|l| l.as_os_str() == INOTIFY_LINK))
            .count() as u64;
    }
    Some(used)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One more instance open in this process is one fewer free. Linux
    /// only: inotify and `/proc` exist nowhere else.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_open_instance_is_counted() {
        let Some(before) = open_instances(Path::new("/proc")) else {
            panic!("this test needs a readable /proc");
        };
        // SAFETY: inotify_init1 takes no pointers; the descriptor is closed
        // below.
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        assert!(fd >= 0, "inotify_init1 failed");
        let during = open_instances(Path::new("/proc"));
        // SAFETY: `fd` is the descriptor opened above and is closed once.
        unsafe { libc::close(fd) };
        let during = during.expect("a readable /proc");
        // Other processes of the same user may open or close instances
        // meanwhile; this process's own descriptor is always among them.
        assert!(during >= 1, "{before} -> {during}");
    }

    /// In a stand-in `/proc`, only `anon_inode:inotify` descriptors of
    /// numbered processes are counted, across processes.
    #[test]
    fn only_inotify_descriptors_of_processes_are_counted() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let proc = dir.path();
        for (pid, links) in [
            ("100", &["anon_inode:inotify", "/dev/null"][..]),
            ("200", &["anon_inode:inotify", "anon_inode:[eventpoll]"][..]),
            ("sys", &["anon_inode:inotify"][..]),
        ] {
            let fd = proc.join(pid).join("fd");
            fs::create_dir(proc.join(pid)).unwrap();
            fs::create_dir(&fd).unwrap();
            for (i, target) in links.iter().enumerate() {
                symlink(target, fd.join(i.to_string())).unwrap();
            }
        }
        symlink(proc.join("100"), proc.join("self")).unwrap();
        assert_eq!(open_instances(proc), Some(2));
    }

    /// A `/proc` without `self` gives no count rather than zero.
    #[test]
    fn an_unreadable_proc_gives_no_count() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(open_instances(dir.path()), None);
    }
}
