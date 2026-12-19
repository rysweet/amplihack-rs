//! Issue #3988: the agent CLI's storage write locks for a link step are
//! taken only after the swap's identity requests, so no session's sign-in
//! write in `~/.claude` or the fallback's folder waits on the network. Each
//! identity read here notes whether either storage lock is held while it
//! runs; the move in must still end with the link standing and no lock left.

use super::credit_link::{self, At, STORAGE_LOCK};
use super::credit_link_move::LINK_IN;
use crate::commands::profile::auto_switch::kit::HostExchange;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::rotate::login_identity::{Budget, Reader, default_read};
use crate::commands::profile::rotate::swap::{Source, swap_with};
use crate::commands::profile::rotate::swap_authorize::Mover;
use crate::commands::profile::rotate::tests_swap::{LOCK, NOW, env, n};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

#[test]
fn the_link_locks_are_not_held_during_the_identity_reads() {
    let e = env();
    let watched = [e.home.join(".claude"), e.root.join("spare")];
    let held: RefCell<Vec<PathBuf>> = RefCell::new(Vec::new());
    let reads = RefCell::new(0usize);
    let inner = default_read();
    let read = |dir: &Path| -> Result<Account, &'static str> {
        *reads.borrow_mut() += 1;
        for w in &watched {
            if w.join(STORAGE_LOCK).exists() {
                held.borrow_mut().push(w.clone());
            }
        }
        inner(dir)
    };
    let budget = Budget::new();
    LINK_IN.with(|c| *c.borrow_mut() = Some(n("spare")));
    let out = swap_with(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
        Reader {
            read: &read,
            budget: &budget,
        },
        None,
        Mover::Hand,
        &HostExchange,
    );
    LINK_IN.with(|c| *c.borrow_mut() = None);
    assert_eq!(out.unwrap(), n("work"));
    assert!(*reads.borrow() > 0, "the swap read identities");
    assert!(
        held.borrow().is_empty(),
        "a storage write lock was held during an identity read: {:?}",
        held.borrow()
    );
    assert_eq!(
        credit_link::load(&e.rs).unwrap().unwrap().at(),
        At::Standing
    );
    for dir in &watched {
        for lock in [LOCK, STORAGE_LOCK] {
            assert!(!dir.join(lock).exists(), "{lock} left in {}", dir.display());
        }
    }
}
