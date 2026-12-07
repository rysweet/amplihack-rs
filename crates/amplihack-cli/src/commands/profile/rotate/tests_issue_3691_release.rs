//! Issue #3691: `profile switch --none` (`switch::release`) that meets the
//! rotator's state lock waits for it with a blocking lock wait and no timer,
//! then removes the pin and `.default`. It never prints a refusal and keeps
//! the hold. Wired from `prelude.rs`.
//!
//! The test holds the lock on its own thread past `cycle::LOCK_WAIT` (the
//! two seconds release used to wait before it refused), while release runs
//! on a second thread. That wait is the test's, not the code's: the code
//! adds no timer.

use crate::commands::profile::ProfileError;
use crate::commands::profile::pointer;
use crate::commands::profile::rotate::Released;
use crate::commands::profile::rotate::cycle::LOCK_WAIT;
use crate::commands::profile::rotate::pin::{self, PinState};
use crate::commands::profile::rotate::switch::release;
use crate::commands::profile::rotate::tests_swap::{Env, env, hold_state_lock, n};
use std::sync::mpsc::channel;
use std::time::Duration;

/// What [`release_while_held`] saw.
pub(in crate::commands::profile::rotate) struct WhileHeld {
    /// Release had not ended when the test let the lock go.
    pub still_waiting: bool,
    /// The pin and `.default` while the lock was held, as read then.
    pub pin_held: PinState,
    pub default_held: bool,
    /// Release's result, once the lock was free.
    pub out: Result<Released, String>,
}

/// Runs `release` on a second thread while this thread holds the state lock
/// for `hold`, then lets the lock go and waits for release to end.
pub(in crate::commands::profile::rotate) fn release_while_held(
    e: &Env,
    hold: Duration,
) -> WhileHeld {
    let held = hold_state_lock(&e.root);
    let (tx, rx) = channel();
    let store = e.store.clone();
    let worker = std::thread::spawn(move || {
        let out = release(&store).map_err(|err| err.to_string());
        let _ = tx.send(());
        out
    });
    let still_waiting = rx.recv_timeout(hold).is_err();
    let pin_held = pin::read(&e.rs);
    let default_held = pointer::exists(&e.root);
    drop(held);
    WhileHeld {
        still_waiting,
        pin_held,
        default_held,
        out: worker.join().unwrap(),
    }
}

#[test]
fn a_release_that_meets_a_held_lock_removes_the_hold_once_the_lock_is_free() {
    let e = env();
    pin::write(&e.rs, &n("spare")).unwrap();
    pointer::write(&e.root, &n("spare")).unwrap();
    // Past the old two-second wait, release has neither refused nor ended.
    let seen = release_while_held(&e, LOCK_WAIT + Duration::from_secs(1));
    assert!(
        seen.still_waiting,
        "release ended under the lock: {:?}",
        seen.out
    );
    assert_eq!(seen.pin_held, PinState::Pinned(n("spare")));
    assert!(seen.default_held);
    let released = seen
        .out
        .expect("release removes the hold once the lock is free");
    assert_eq!(
        released,
        Released {
            pin: true,
            default: true
        }
    );
    assert_eq!(pin::read(&e.rs), PinState::None);
    assert_eq!(pointer::read(&e.root).unwrap(), None);
}

/// A `.default` that cannot be removed after the pin is gone exits non-zero
/// and says the pin is gone and `.default` remains.
#[test]
fn a_release_that_removes_the_pin_but_not_the_default_says_so() {
    let e = env();
    pin::write(&e.rs, &n("spare")).unwrap();
    let default = e.root.join(".default");
    std::fs::create_dir(&default).unwrap();
    std::fs::write(default.join("inside"), "x").unwrap();
    let err = release(&e.store).unwrap_err();
    assert!(
        matches!(err, ProfileError::RotateReleasePartial(_)),
        "{err:?}"
    );
    assert!(
        err.to_string()
            .ends_with("; the pin is gone and .default remains"),
        "{err}"
    );
    assert_eq!(pin::read(&e.rs), PinState::None, "the rotator is released");
    assert!(default.join("inside").exists());
}
