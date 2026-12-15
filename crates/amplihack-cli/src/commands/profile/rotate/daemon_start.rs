//! The watch's cycle context, made once when the watch starts. Issue #3157:
//! the start is where the watch writes its `shared live:` line and its
//! record of the live login, before its first cycle. Wired from
//! `daemon.rs`, for its line budget, so a test can take the start path the
//! watch takes without running the watch's loop.

use super::super::cycle::Ctx;
use super::super::settings::Settings;
use crate::commands::profile::store::ProfileStore;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// The context of the watch on `store`, stopped by `stop`: real readers,
/// and, when the record of each rotator's live login is on, this rotator's
/// record written at once (`shared_live::start`).
pub(in crate::commands::profile::rotate) fn ctx(
    store: &ProfileStore,
    home: PathBuf,
    s: Settings,
    stop: &Arc<AtomicBool>,
) -> Ctx {
    let mut ctx = Ctx::new(store.clone(), home, s).with_rereads();
    ctx.stop = Some(stop.clone());
    super::super::prelude::shared_live::start(&ctx); // #3157: one line, and the record
    ctx
}
