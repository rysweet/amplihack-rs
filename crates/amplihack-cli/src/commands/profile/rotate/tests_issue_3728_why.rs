//! Issue #3728, point 4: each plan login counted as not measured is named
//! with why, on the `overflow:` stay line of every cycle that stays on a
//! credit login (point 2). The snapshot and the cycle's view are built by
//! hand; the login names are invented. The tests check the parts of the
//! line, never a whole sentence.

use super::unmeasured;
use crate::commands::profile::auto_switch::kit::Counter;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::decide::target_seen::Seen;
use crate::commands::profile::rotate::identify::{LiveId, Skip};
use crate::commands::profile::rotate::log::msg;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::Snap;
use crate::commands::profile::rotate::pin::PinState;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

/// A snapshot on the credit login `meadow`, with `busy` skipped for a
/// running session held by process 4242 and `lent` skipped as leased.
fn snap() -> Snap {
    let holder = Counter {
        pid: 4242,
        exe: "claude".into(),
    };
    Snap {
        live: LiveId::Known(n("meadow")),
        proto: None,
        account: None,
        trusted_live: None,
        identity_refusal: None,
        identity_cause: None,
        ended_owner: None,
        candidate_refusals: Vec::new(),
        candidates: vec![n("quiet"), n("tried"), n("stale")],
        skips: vec![(n("busy"), Skip::SessionRunning), (n("lent"), Skip::Leased)],
        sees_sessions: true,
        unreadable: Vec::new(),
        counted: [("busy".to_string(), holder)].into(),
        overflow: Vec::new(),
        pin: PinState::None,
        ignored: Vec::new(),
        unmarked: Vec::new(),
        detected_mark: None,
        home_no_oauth: false,
        candidate_accounts: Vec::new(),
        live_excluded: false,
        sign_in_ends: Default::default(),
        sign_in_logins: Default::default(),
        linked_session: None,
        link_refused: None,
    }
}

/// The cycle saw `quiet` and `tried` answer HTTP 429 and found the reset
/// `stale` stated pass. Issue #3848: no test call is made on either.
fn seen() -> Seen {
    let mut s = Seen::default();
    s.extra.labels.insert(n("quiet"), ProbeLabel::Http429);
    s.extra.labels.insert(n("tried"), ProbeLabel::Http429);
    s.passed = vec![n("stale")];
    s
}

#[test]
fn each_login_not_measured_is_named_with_why() {
    let names = ["busy", "lent", "quiet", "tried", "stale", "other"].map(n);
    let got = unmeasured(&snap(), &seen(), &names);
    let why = |who: &str| {
        let u = got.iter().find(|u| u.name.as_str() == who).unwrap();
        u.why.clone().unwrap()
    };
    assert!(why("busy").contains("session running"));
    assert!(why("busy").contains("4242"), "names the holding process");
    assert_eq!(why("lent"), Skip::Leased.as_str());
    assert_eq!(why("quiet"), ProbeLabel::Http429.as_str());
    assert_eq!(why("tried"), ProbeLabel::Http429.as_str());
    assert!(!why("tried").contains("test call"), "{}", why("tried"));
    assert!(why("stale").contains("reset passed"));
    assert!(why("other").contains("no reading"));
}

#[test]
fn the_stay_line_says_why_it_stays_and_names_each_login_once_with_its_reason() {
    let names = ["busy", "quiet"].map(n);
    let unread = unmeasured(&snap(), &seen(), &names);
    let below = msg::stay_on_credit(&n("meadow"), false, (None, &[], &unread));
    let spent = msg::stay_on_credit(&n("meadow"), true, (None, &[], &unread));
    for line in [&below, &spent] {
        assert!(line.contains("meadow"), "{line}");
        assert_eq!(line.matches("busy").count(), 1, "{line}");
        assert!(line.contains("4242") && line.contains(ProbeLabel::Http429.as_str()));
        assert!(line.contains("2 not measured"), "{line}");
    }
    assert!(below.contains("below its thresholds"), "{below}");
    assert!(spent.contains("no login with room"), "{spent}");
}
