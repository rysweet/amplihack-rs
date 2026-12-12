//! Synthetic identity endpoint replies. No network, real credentials or processes.
use super::*;
use crate::commands::profile::usage_direct::{TestTransport, account_with};
use std::cell::Cell;

const ENDED: &str = "This login reached its time limit and cannot be renewed. Run claude auth login to sign in again.";

struct Answer {
    status: u16,
    body: String,
    error_response: bool,
    calls: Cell<usize>,
}
impl TestTransport for Answer {
    fn send(
        &self,
        request: ureq::Request,
        payload: Option<&str>,
    ) -> Result<ureq::Response, Box<ureq::Error>> {
        self.calls.set(self.calls.get() + 1);
        assert_eq!(request.method(), "GET");
        assert!(request.url().ends_with("/api/oauth/profile"));
        assert!(payload.is_none(), "identity reads must never refresh");
        let response = ureq::Response::new(self.status, "fixture", &self.body).unwrap();
        if self.error_response {
            Err(Box::new(ureq::Error::Status(self.status, response)))
        } else {
            Ok(response)
        }
    }
}

fn read_answer(status: u16, body: String, error_response: bool) -> &'static str {
    let l = login();
    let before = fs::read(l.path()).unwrap();
    let entries = l.entries();
    let answer = Answer {
        status,
        body,
        error_response,
        calls: Cell::new(0),
    };
    let (ep, warnings) = Endpoints::resolve(
        Some(OsStr::new("http://127.0.0.1:9")),
        Some(OsStr::new("http://127.0.0.1:9/token")),
    );
    assert!(warnings.is_empty());
    let clock = VirtualClock::new();
    let counter = AtomicUsize::new(0);
    let ctx = Ctx::new(&clock, &counter, HANG_GUARD).with_transport(&answer);
    let result = account_with(&ep, &l.dir, Duration::from_secs(5), now_ms(), &ctx);
    assert_eq!(answer.calls.get(), 1, "one identity invocation");
    assert_eq!(fs::read(l.path()).unwrap(), before);
    assert_eq!(
        l.entries(),
        entries,
        "no refresh, journal or scratch writes"
    );
    result.unwrap_err()
}

fn failure(kind: &str, message: &str) -> String {
    json!({"type":"error", "error":{"type":kind, "message":message}}).to_string()
}

#[test]
fn specific_nonrenewable_identity_failure_has_a_fixed_redacted_reason() {
    for error_response in [true, false] {
        for message in [
            ENDED.to_string(),
            format!("Failed to authenticate: {ENDED}"),
        ] {
            assert_eq!(
                read_answer(
                    401,
                    failure("authentication_error", &message),
                    error_response
                ),
                reason::SIGN_IN_ENDED
            );
        }
    }
    assert!(reason::needs_sign_in(reason::SIGN_IN_ENDED));
    assert!(reason::ended_login(reason::SIGN_IN_ENDED));
    assert!(reason::ended_login(reason::NO_TOKEN));
}

#[test]
fn other_statuses_and_authentication_messages_remain_inconclusive() {
    for (status, expected) in [
        (400, reason::HTTP_4XX),
        (403, reason::HTTP_403),
        (429, reason::HTTP_429),
        (500, reason::HTTP_5XX),
    ] {
        assert_eq!(
            read_answer(status, failure("authentication_error", ENDED), true),
            expected
        );
        assert!(!reason::ended_login(expected));
    }
    for body in [
        failure("api_error", ENDED),
        failure("authentication_error", "Invalid bearer token"),
        failure("authentication_error", "Token expired"),
        failure("authentication_error", "This login reached its time limit"),
        failure(
            "authentication_error",
            "This login reached its time limit and cannot be renewed yet",
        ),
        failure(
            "authentication_error",
            &format!("Unrelated error quoting: {ENDED}"),
        ),
        json!({"error":ENDED}).to_string(),
        json!({"message":ENDED}).to_string(),
        "not JSON FAKE-SECRET-3808".to_string(),
    ] {
        assert_eq!(read_answer(401, body, true), reason::HTTP_401);
    }
    for why in [
        reason::HTTP_401,
        reason::EXPIRED,
        reason::NO_REFRESH_TOKEN,
        reason::REFRESH_REJECTED,
        reason::TIMEOUT,
        reason::TRANSPORT,
        reason::UNPARSEABLE,
        reason::UNREADABLE_CREDS,
    ] {
        assert!(!reason::ended_login(why), "{why}");
    }
}

#[test]
fn malformed_and_oversize_identity_bodies_cannot_supply_ended_evidence() {
    let mut oversized = failure("authentication_error", ENDED);
    oversized.push_str(&" ".repeat(MAX_BODY as usize));
    assert_eq!(read_answer(401, oversized, true), reason::UNPARSEABLE);
    assert_eq!(
        read_answer(200, failure("authentication_error", ENDED), false),
        reason::UNPARSEABLE
    );
}
