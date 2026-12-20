//! The direct usage read (issue #1844): one `GET /api/oauth/usage` with the
//! login's own OAuth token, refreshing the token at most once under Claude's
//! `.oauth_refresh.lock`. Beside it, the server identity read (issue #1886,
//! [`account`]): one `GET /api/oauth/profile` with the same token handling
//! and no refresh of its own; the rotator renews an expired login first
//! through [`refresh_expired_noted`] (issue #2378). Issue #3813: the
//! stored-token read ([`read_stored`]) for an excluded login sends the one
//! `GET` with the stored token and has no refresh at all.
//!
//! The token is held in memory only, in [`Token`], which has no `Display`
//! and a redacting `Debug`. It is sent only in the `Authorization` header
//! and the refresh body, and never appears in a URL, an error, a log line or
//! a child's environment. Every failure is one of the fixed texts in
//! [`reason`]. A usage 429 also exposes its parsed retry deadline. Response
//! bodies, error messages, and raw header values stay internal.

use super::auto_switch::kit::{
    CREDS, dir_writable_by_others, euid, read_bounded_nofollow, release_refresh_lock_at,
    take_refresh_lock_at, writable_by_others,
};
use super::rotate::identify::Account;
use super::usage_parse::UsageReport;
use super::usage_request::{ExtraUsageShape, Limits, parse_limits};
use super::usage_retry;
use amplihack_utils::clock::{Clock, SystemClock};
use amplihack_utils::secure_files::PrivateTemp;
use serde_json::{Value, json};
use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::net::{SocketAddr, ToSocketAddrs};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use ureq::Error as HttpError;
use ureq::ErrorKind;

pub(super) const API_BASE_ENV: &str = "AMPLIHACK_PROFILE_USAGE_API_BASE";
pub(super) const TOKEN_URL_ENV: &str = "AMPLIHACK_PROFILE_USAGE_TOKEN_URL";
/// Set by the test harness (#1699). With it, a read never goes to an
/// endpoint that is not loopback.
const TEST_GUARD_ENV: &str = "AMPLIHACK_TEST_HOME_GUARD";
pub(super) const DEFAULT_API_BASE: &str = "https://api.anthropic.com";
/// The token endpoint Claude Code 2.1.316 uses.
pub(super) const DEFAULT_TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
pub(super) const USAGE_PATH: &str = "/api/oauth/usage";
/// Issue #1886: the OAuth profile endpoint Claude Code's `/status` reads.
/// It reports the account and organization of the token it is sent.
pub(super) const PROFILE_PATH: &str = "/api/oauth/profile";
/// The beta header Claude Code sends with OAuth requests.
pub(super) const BETA: &str = "oauth-2025-04-20";
pub(super) const USER_AGENT: &str = "amplihack-profile-usage";
/// Claude Code's public OAuth client id: the `CLIENT_ID` of the production
/// OAuth configuration in Claude Code 2.1.316, next to the
/// `platform.claude.com` URLs. It identifies the application, not a user.
pub(super) const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
/// Response bodies and the credentials file past this are not used.
pub(super) const MAX_BODY: u64 = 64 * 1024;
/// A token this close to its expiry is refreshed before it is used.
pub(super) const REFRESH_MARGIN_SECS: i64 = 60;
pub(super) const MAX_TOKEN: usize = 4096;
/// One year: no token lives longer.
pub(super) const MAX_EXPIRES_IN: i64 = 31_536_000;
/// The longest connect and read step. The whole read, every request in
/// it, has the one probe deadline ([`Deadline`]).
pub(super) const MAX_STEP: Duration = Duration::from_secs(10);
pub(super) const MIN_STEP: Duration = Duration::from_millis(500);
/// A refresh POST is sent only with at least this much of the read's
/// deadline left, and its connect and read steps are at least this long. A
/// refresh can retire the old refresh token (RFC 6749 section 6, RFC 9700
/// section 4.14.2); one given up on before its answer arrives can leave the
/// login with no working refresh token. Skipping a refresh costs one
/// `timeout` row. The budget makes an abandoned refresh less likely but
/// cannot rule it out; one that is abandoned is reported as
/// `refresh not saved` ([`post_failure`]), with the warning to log in again.
pub(super) const REFRESH_BUDGET: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(20);

/// The fixed failure texts. None holds a path, a token or a response body.
///
/// Each reason is declared once, in the `reasons!` list below, which makes
/// the text constant (`reason::NO_FILE`), the [`reason::Reason`] variant and
/// [`reason::Reason::ALL`] from the same line. A reason cannot have a
/// constant without a variant, and a `match` on `Reason` with no wildcard,
/// as `rotate::probe_reading::direct_label` has, does not compile until a
/// new reason is classified there (issue #2910). Two reasons sharing a text
/// would give `parse` an unreachable arm, which clippy's `-D warnings`
/// refuses and the round trip in `rotate/tests_issue_2910_label.rs` fails.
pub(super) mod reason {
    macro_rules! reasons {
        ($($(#[$doc:meta])* $konst:ident = $variant:ident: $text:literal;)+) => {
            /// One failure reason of a direct read. Its text is
            /// [`Reason::as_str`]; the constant of the same name holds the
            /// same text.
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub enum Reason {
                $($variant,)+
            }

            impl Reason {
                /// Every reason, in the order declared.
                #[cfg(test)]
                pub const ALL: &'static [Reason] = &[$(Reason::$variant,)+];

                /// The fixed text of the reason.
                pub const fn as_str(self) -> &'static str {
                    match self {
                        $(Reason::$variant => $text,)+
                    }
                }

                /// The reason whose text is `text`; `None` for any other text.
                pub fn parse(text: &str) -> Option<Reason> {
                    match text {
                        $($text => Some(Reason::$variant),)+
                        _ => None,
                    }
                }
            }

            $($(#[$doc])* pub const $konst: &str = Reason::$variant.as_str();)+
        };
    }

    reasons! {
        NO_FILE = NoFile: "no credentials file";
        REFUSED = Refused: "credentials refused";
        NO_TOKEN = NoToken: "no oauth token";
        /// Issue #3808: the identity endpoint's specific nonrenewable login
        /// time-limit refusal. Generic HTTP/authentication errors are not this.
        /// Issue #3854: also a direct read's verdict on a login that
        /// records a refresh token past its time limit
        /// (`refreshTokenExpiresAt`) when its access token is expired or the
        /// usage endpoint refused it with `401`; no refresh is sent for it.
        /// An access token that has not expired is read with, and is not
        /// refreshed.
        SIGN_IN_ENDED = SignInEnded: "sign-in ended";
        EXPIRED = Expired: "token expired";
        TIMEOUT = Timeout: "timeout";
        TRANSPORT = Transport: "transport";
        UNPARSEABLE = Unparseable: "unparseable";
        CREDITS_ON = CreditsOn: "usage credits on";
        REFRESH_BUSY = RefreshBusy: "refresh busy";
        REFRESH_REFUSED = RefreshRefused: "refresh refused";
        REFRESH_FAILED = RefreshFailed: "refresh failed";
        /// Issue #3645: the token server answered the refresh request with
        /// `400`, the status RFC 6749 section 5.2 gives a rejected grant
        /// (`invalid_grant`, which includes a refresh token past its time
        /// limit) or a malformed request. As with `refresh failed`, the old
        /// refresh token is still on file; unlike it, this is the server's
        /// verdict on the login and not a rate limit, a redirect or a
        /// request that never arrived. Issue #2378: the status is in the
        /// text, so the `needs sign-in` alert gives the refresh answer.
        REFRESH_REJECTED = RefreshRejected: "refresh rejected (http 400)";
        /// Issue #2378: as [`REFRESH_REJECTED`], for a `401`, the status RFC
        /// 6749 section 5.2 gives a client the server did not authenticate
        /// (`invalid_client`). A server may also give it for a refresh token
        /// past its time limit. Use [`refresh_rejected`] to test for either.
        REFRESH_UNAUTHORIZED = RefreshUnauthorized: "refresh rejected (http 401)";
        REFRESH_NOT_SAVED = RefreshNotSaved: "refresh not saved";
        /// Issue #2271: the token is at or past its `expiresAt` and the login
        /// holds no usable refresh token, so nothing can renew it. [`read`]
        /// returns it before any request, whether or not refresh is allowed.
        NO_REFRESH_TOKEN = NoRefreshToken: "no refresh token";
        /// The credentials file is there and private, but its content is not a
        /// login this read recognises: not JSON, not the expected shape, or a
        /// token field holding a value [`Token`] rejects. This is not a verdict
        /// on the login (the format is not a documented contract and can drift),
        /// so unlike [`NO_TOKEN`] it is never final: `usage_source` falls back
        /// to `claude` and the rotator warns about it.
        UNREADABLE_CREDS = UnreadableCreds: "unreadable credentials";
        HTTP_401 = Http401: "http 401";
        HTTP_403 = Http403: "http 403";
        HTTP_429 = Http429: "http 429";
        RETRY_STATE = RetryState: "usage retry state unavailable";
        RETRY_BUSY = RetryBusy: "usage retry lock busy";
        RETRY_NOT_SAVED = RetryNotSaved: "http 429 (usage retry deadline not saved)";
        HTTP_3XX = Http3xx: "http 3xx";
        HTTP_4XX = Http4xx: "http 4xx";
        HTTP_5XX = Http5xx: "http 5xx";
    }

    /// Issue #2378: whether a read that ended with `why` leaves a login only
    /// a fresh sign-in can renew: the token server rejected its refresh
    /// (`refresh rejected (http 400)`, which includes a login past its time
    /// limit, or `refresh rejected (http 401)`), it
    /// holds no refresh token for an expired access token (`no refresh
    /// token`), or it holds no access token (`no oauth token`). Every other
    /// reason says nothing final about the login.
    pub fn needs_sign_in(why: &str) -> bool {
        refresh_rejected(why) || why == NO_REFRESH_TOKEN || ended_login(why)
    }

    /// Conclusive ended-login evidence, separate from refresh failures and
    /// access-token expiry. Ownership must still be proved before recovery.
    pub fn ended_login(why: &str) -> bool {
        matches!(why, NO_TOKEN | SIGN_IN_ENDED)
    }

    /// Issue #3645: whether `why` is the token server rejecting a refresh,
    /// with `400` ([`REFRESH_REJECTED`]) or `401` ([`REFRESH_UNAUTHORIZED`]).
    pub fn refresh_rejected(why: &str) -> bool {
        matches!(why, REFRESH_REJECTED | REFRESH_UNAUTHORIZED)
    }
}

/// Issue #2378: whether a token whose record gives `expires_at_ms` is at or
/// past its expiry at `now_ms`. Both are epoch milliseconds, which are UTC
/// by definition; no local time enters the comparison. A record with no
/// `expiresAt` never counts as expired.
pub(super) fn expired_at(expires_at_ms: Option<i64>, now_ms: i64) -> bool {
    expires_at_ms.is_some_and(|at| at <= now_ms)
}

/// Refreshes holding a lock right now, in this process.
static REFRESHING: AtomicUsize = AtomicUsize::new(0);

// ---------------------------------------------------------------------------
// Endpoints
// ---------------------------------------------------------------------------

/// The two URLs a read uses, checked once per command or cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Endpoints {
    api: String,
    token: String,
    usable: bool,
}

impl Endpoints {
    /// The endpoints from the two variables; a refused value gives a fixed
    /// warning and the default. Empty counts as unset.
    #[cfg(test)]
    pub(super) fn resolve(api: Option<&OsStr>, token: Option<&OsStr>) -> (Self, Vec<String>) {
        Self::build(api, token, false)
    }

    /// As [`Endpoints::resolve`], reading the variables and the test guard
    /// through `get`.
    pub(super) fn resolve_with(get: impl Fn(&str) -> Option<OsString>) -> (Self, Vec<String>) {
        let guard = get(TEST_GUARD_ENV).is_some_and(|v| !v.is_empty());
        let api = get(API_BASE_ENV);
        let token = get(TOKEN_URL_ENV);
        Self::build(api.as_deref(), token.as_deref(), guard)
    }

    /// [`Endpoints::resolve_with`] with the real environment.
    pub(super) fn from_env() -> (Self, Vec<String>) {
        Self::resolve_with(|k| std::env::var_os(k))
    }

    fn build(api: Option<&OsStr>, token: Option<&OsStr>, guard: bool) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        let mut pick = |value: Option<&OsStr>, var: &str, default: &str| -> String {
            match value.filter(|v| !v.is_empty()) {
                None => default.to_string(),
                Some(v) => match v.to_str().filter(|s| base_ok(s)) {
                    Some(s) => s.to_string(),
                    None => {
                        warnings.push(refused_warning(var));
                        default.to_string()
                    }
                },
            }
        };
        let api = pick(api, API_BASE_ENV, DEFAULT_API_BASE)
            .trim_end_matches('/')
            .to_string();
        let token = pick(token, TOKEN_URL_ENV, DEFAULT_TOKEN_URL);
        let both_loopback = loopback(&api) && loopback(&token);
        let ep = Self {
            api,
            token,
            usable: !guard || both_loopback,
        };
        (ep, warnings)
    }

    pub(super) fn usage_url(&self) -> String {
        let mut url = self.api.clone();
        url.push_str(USAGE_PATH);
        url
    }

    pub(super) fn profile_url(&self) -> String {
        let mut url = self.api.clone();
        url.push_str(PROFILE_PATH);
        url
    }

    pub(super) fn token_url(&self) -> &str {
        &self.token
    }

    /// Plain `http` is allowed only when both endpoints are loopback.
    pub(super) fn https_only(&self) -> bool {
        !(loopback(&self.api) && loopback(&self.token))
    }

    /// False under the test guard unless both endpoints are loopback: a
    /// test process never reaches a real endpoint.
    pub(super) fn usable(&self) -> bool {
        self.usable
    }

    /// The usage clock, with a fixed wall time for isolated subprocess tests.
    pub(super) fn usage_now_ms(&self) -> i64 {
        #[cfg(debug_assertions)]
        if !self.https_only()
            && std::env::var_os(TEST_GUARD_ENV).is_some_and(|v| !v.is_empty())
            && let Ok(raw) = std::env::var("AMPLIHACK_TEST_USAGE_NOW_MS")
            && let Ok(now) = raw.parse::<i64>()
        {
            return now;
        }
        chrono::Utc::now().timestamp_millis()
    }
}

/// Never repeats the refused value.
fn refused_warning(var: &str) -> String {
    format!(
        "warning: ignored {var} (use https:// or a loopback http:// address); using the default"
    )
}

/// A value an endpoint may take: `https://<host>...`, or `http://` with the
/// host exactly `127.0.0.1`, `[::1]` or `localhost`, each with an optional
/// port and path. The scheme is matched case-sensitively. Whitespace,
/// control characters, `@`, `?` and `#` are refused anywhere.
pub(super) fn base_ok(s: &str) -> bool {
    if s.chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '@' | '?' | '#'))
    {
        return false;
    }
    if let Some(rest) = s.strip_prefix("https://") {
        let (host, port) = split_authority(rest);
        return !host.is_empty() && port_ok(port);
    }
    s.strip_prefix("http://").is_some_and(|rest| {
        let (host, port) = split_authority(rest);
        is_loopback_host(host) && port_ok(port)
    })
}

/// The host and the port text of `rest`, the URL after its scheme.
fn split_authority(rest: &str) -> (&str, Option<&str>) {
    let authority = rest.split('/').next().unwrap_or("");
    if let Some(v6) = authority.strip_prefix('[') {
        return match v6.split_once(']') {
            Some((inner, tail)) => {
                let host = &authority[..inner.len() + 2];
                match tail {
                    "" => (host, None),
                    t => match t.strip_prefix(':') {
                        Some(p) => (host, Some(p)),
                        None => ("", None),
                    },
                }
            }
            None => ("", None),
        };
    }
    match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    }
}

fn port_ok(port: Option<&str>) -> bool {
    port.is_none_or(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "[::1]" | "localhost")
}

/// An accepted endpoint whose host is loopback, by either scheme.
fn loopback(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"));
    rest.is_some_and(|r| is_loopback_host(split_authority(r).0))
}

/// SR-7: the host `ureq` parsed from `url` agrees with the text check, so a
/// URL the two read differently is never used.
fn parsed_agrees(req: &ureq::Request, url: &str) -> bool {
    let Ok(parsed) = req.request_url() else {
        return false;
    };
    let host = parsed.host();
    let shown = if host.contains(':') && !host.starts_with('[') {
        let mut h = String::from("[");
        h.push_str(host);
        h.push(']');
        h
    } else {
        host.to_string()
    };
    let plain = parsed.scheme() == "http";
    match (plain, loopback(url)) {
        (true, _) => is_loopback_host(&shown),
        (false, true) => is_loopback_host(&shown),
        (false, false) => !is_loopback_host(&shown),
    }
}

// ---------------------------------------------------------------------------
// Tokens and the credentials file
// ---------------------------------------------------------------------------

/// An OAuth token: 1 to 4096 bytes, each a printable ASCII character other
/// than a space. No `Display`, and its `Debug` is redacted.
pub(super) struct Token(String);

impl Token {
    pub(super) fn parse(s: &str) -> Option<Self> {
        let ok =
            (1..=MAX_TOKEN).contains(&s.len()) && s.bytes().all(|b| (0x21..=0x7e).contains(&b));
        ok.then(|| Self(s.to_string()))
    }

    fn header(&self) -> String {
        let mut h = String::from("Bearer ");
        h.push_str(&self.0);
        h
    }

    fn same(&self, other: &Self) -> bool {
        self.0 == other.0
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

/// The login in a `.credentials.json`: its OAuth tokens, the expiry in
/// milliseconds, and the whole document, so a refresh keeps every other
/// field. `Debug` is redacted.
pub(super) struct Creds {
    access: Token,
    refresh: Option<Token>,
    /// A `refreshToken` was there but [`Token`] rejected it: `refresh` is
    /// `None`, yet the login is not known to have no refresh token.
    refresh_rejected: bool,
    expires_at_ms: Option<i64>,
    /// Issue #3854: `refreshTokenExpiresAt` in epoch milliseconds, when the
    /// login records a usable one. Never shown or logged.
    refresh_ends_at_ms: Option<i64>,
    whole: Value,
}

const RETRY_KEYS: &str = "amplihackUsageRetryKeys";

impl Creds {
    fn retry_key(&self, endpoint: &str) -> usage_retry::Key {
        let scope = usage_retry::Key::new(endpoint, "");
        self.whole["claudeAiOauth"][RETRY_KEYS][scope.as_str()]
            .as_str()
            .and_then(usage_retry::Key::parse)
            .unwrap_or_else(|| {
                let token = self.refresh.as_ref().unwrap_or(&self.access);
                usage_retry::Key::new(endpoint, token.as_str())
            })
    }

    /// `claudeAiOauth.accessToken` is required; `refreshToken` and
    /// `expiresAt` are used when they can be.
    #[cfg(test)]
    pub(super) fn parse(raw: &[u8]) -> Option<Self> {
        Self::read(raw).ok()
    }

    /// [`Creds::parse`] with the reason it failed. Only a document that says
    /// plainly there is no login is [`reason::NO_TOKEN`]:
    ///
    /// - an empty JSON object, `{}`;
    /// - a `claudeAiOauth` object whose `accessToken` is absent, `null` or
    ///   the empty string.
    ///
    /// Everything else that is not a usable login is
    /// [`reason::UNREADABLE_CREDS`], which falls back to `claude`: text that
    /// is not JSON (a format change, a file caught mid-write), a document
    /// that is not an object, a `claudeAiOauth` that is not an object, an
    /// `accessToken` that is not a string or that [`Token`] rejects, and a
    /// non-empty object with no `claudeAiOauth`. That last one is a
    /// judgement call: it may be an API-key login (`primaryApiKey`) or a
    /// renamed login key, and only `claude` can tell.
    pub(super) fn read(raw: &[u8]) -> Result<Self, &'static str> {
        use reason::{NO_TOKEN, UNREADABLE_CREDS};
        let whole: Value = serde_json::from_slice(raw).map_err(|_| UNREADABLE_CREDS)?;
        let top = whole.as_object().ok_or(UNREADABLE_CREDS)?;
        let oauth = match top.get("claudeAiOauth") {
            None if top.is_empty() => return Err(NO_TOKEN),
            None => return Err(UNREADABLE_CREDS),
            Some(v) => v.as_object().ok_or(UNREADABLE_CREDS)?,
        };
        let access = match field(oauth, "accessToken") {
            Field::Absent => return Err(NO_TOKEN),
            Field::Rejected => return Err(UNREADABLE_CREDS),
            Field::Token(t) => t,
        };
        let refresh = field(oauth, "refreshToken");
        let expires_at_ms = oauth.get("expiresAt").and_then(Value::as_i64);
        let refresh_ends_at_ms = oauth.get(REFRESH_ENDS_AT).and_then(epoch_ms);
        let (refresh, refresh_rejected) = match refresh {
            Field::Absent => (None, false),
            Field::Rejected => (None, true),
            Field::Token(t) => (Some(t), false),
        };
        Ok(Self {
            access,
            refresh,
            refresh_rejected,
            expires_at_ms,
            refresh_ends_at_ms,
            whole,
        })
    }

    /// Issue #3854: the login records that its refresh token's time limit
    /// is at or before `now_ms`, so no refresh can renew it.
    fn refresh_ended(&self, now_ms: i64) -> bool {
        expired_at(self.refresh_ends_at_ms, now_ms)
    }

    /// Issue #3854: the refresh token is past its recorded time limit and
    /// the access token is at or past its `expiresAt`. An access token that
    /// has not expired, even inside [`REFRESH_MARGIN_SECS`], or one with no
    /// `expiresAt`, still reads usage, so the login is not ended yet.
    fn sign_in_ended(&self, now_ms: i64) -> bool {
        self.refresh_ended(now_ms) && expired_at(self.expires_at_ms, now_ms)
    }
}

/// The login field that records when its refresh token stops working.
const REFRESH_ENDS_AT: &str = "refreshTokenExpiresAt";
/// An integer below this is epoch seconds; at or above it, milliseconds.
const MS_FROM: i64 = 100_000_000_000;

/// Issue #3854: a positive JSON integer read as epoch milliseconds, a value
/// below [`MS_FROM`] being seconds. Anything else is `None`.
fn epoch_ms(v: &Value) -> Option<i64> {
    let n = v.as_i64().filter(|n| *n > 0)?;
    if n < MS_FROM {
        n.checked_mul(1000)
    } else {
        Some(n)
    }
}

/// Issue #3854: whether the login in `creds_dir` records a refresh token
/// whose `refreshTokenExpiresAt` is at or before `now_ms`. A `claude`
/// started for such a login tries a refresh of its own once its access token
/// is due for one, which it decides by its own margin and clock, fails, and
/// empties the login file; so no `claude` is started for it at all. `false`
/// when the refresh token has no recorded limit, a limit still ahead, or the
/// file cannot be read. Reads the file as every direct read does; sends
/// nothing and writes nothing.
pub(super) fn refresh_ended(creds_dir: &Path, now_ms: i64) -> bool {
    load(creds_dir).is_ok_and(|creds| creds.refresh_ended(now_ms))
}

/// Issue #3854: [`refresh_ended`] by the usage clock, for a caller that
/// starts `claude` with no usage read of its own, so its check and the
/// usage read's agree.
pub(super) fn refresh_ended_now(creds_dir: &Path) -> bool {
    refresh_ended(creds_dir, Endpoints::from_env().0.usage_now_ms())
}

/// A token field of `claudeAiOauth`: absent (missing, `null` or `""`), a
/// value present but rejected (not a string, or refused by [`Token::parse`]),
/// or a usable token.
enum Field {
    Absent,
    Rejected,
    Token(Token),
}

fn field(oauth: &serde_json::Map<String, Value>, key: &str) -> Field {
    match oauth.get(key) {
        None | Some(Value::Null) => Field::Absent,
        Some(Value::String(s)) if s.is_empty() => Field::Absent,
        Some(Value::String(s)) => Token::parse(s).map_or(Field::Rejected, Field::Token),
        Some(_) => Field::Rejected,
    }
}

impl std::fmt::Debug for Creds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Creds(<redacted>)")
    }
}

/// `expires_in` from a token answer: a JSON integer from 1 to one year.
pub(super) fn expires_in(v: &Value) -> Option<i64> {
    if !(v.is_i64() || v.is_u64()) {
        return None;
    }
    v.as_i64().filter(|s| (1..=MAX_EXPIRES_IN).contains(s))
}

/// The credentials in `dir`, read without following a symlink and only when
/// the file is the user's own and no one else can write it.
fn load(dir: &Path) -> Result<Creds, &'static str> {
    // Issue #3988: a folder holding the rotator's recorded credit link has
    // no login of its own; its login is the host file, read from there.
    if super::rotate::swap_check::credit_linked(&dir.join(CREDS)) {
        return Err(reason::NO_FILE);
    }
    match read_bounded_nofollow(&dir.join(CREDS), MAX_BODY) {
        Ok(None) => Err(reason::NO_FILE),
        Ok(Some((raw, meta))) => {
            if meta.uid() != euid() || writable_by_others(&meta) || meta.mode() & 0o020 != 0 {
                return Err(reason::REFUSED);
            }
            Creds::read(&raw)
        }
        Err(_) => Err(reason::REFUSED),
    }
}

/// Check local OAuth token presence with the same validation as a request.
/// No credential value leaves this function and no request is made.
pub(super) fn token_present(dir: &Path) -> Result<(), &'static str> {
    load(dir).map(|_| ())
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// The fixed reason for a `ureq` error: the status class, or the transport
/// error kind. The only code that looks at a `ureq::Error`; it never reads
/// a body, a URL or a message.
pub(super) fn map_err(e: &ureq::Error) -> &'static str {
    match e {
        HttpError::Status(code, _) => status_reason(*code),
        HttpError::Transport(t) => {
            let io_timeout = std::error::Error::source(t)
                .and_then(|s| s.downcast_ref::<std::io::Error>())
                .is_some_and(|io| timed_out(io.kind()));
            if t.kind() == ErrorKind::Io && io_timeout {
                reason::TIMEOUT
            } else {
                reason::TRANSPORT
            }
        }
    }
}

/// The reason for a refresh POST that ended in an error.
///
/// `refresh failed` (the old refresh token is still in force) covers only
/// what provably did not reach the token server or was refused by it: a 4xx
/// status, and a failure before or during the connect (DNS, TCP, TLS
/// handshake, a bad URL or proxy), which comes before any of the request is
/// written. The DNS lookup is bounded by [`bounded_lookup`], so a stalled
/// resolver ends as `ErrorKind::Dns` and not as an I/O timeout.
///
/// Everything else is `refresh not saved`, which comes with the warning to
/// log in again, because it can follow a request the server received and
/// acted on: a 5xx (a 502, 504, 520 or 524 from a proxy in front of the
/// token server can follow a request the origin received and handled), a
/// timeout or I/O error while writing the request or waiting for the answer,
/// and a malformed answer.
pub(super) fn post_failure(e: &ureq::Error) -> &'static str {
    match e {
        HttpError::Status(code, _) => refresh_status(*code),
        HttpError::Transport(t) => match t.kind() {
            ErrorKind::InvalidUrl
            | ErrorKind::UnknownScheme
            | ErrorKind::Dns
            | ErrorKind::InsecureRequestHttpsOnly
            | ErrorKind::ConnectionFailed
            | ErrorKind::InvalidProxyUrl
            | ErrorKind::ProxyConnect
            | ErrorKind::ProxyUnauthorized => reason::REFRESH_FAILED,
            ErrorKind::TooManyRedirects
            | ErrorKind::BadStatus
            | ErrorKind::BadHeader
            | ErrorKind::Io
            | ErrorKind::HTTP => reason::REFRESH_NOT_SAVED,
        },
    }
}

/// The reason for a refresh answer with a status other than 200. A 3xx (a
/// redirect, not followed) or 4xx is the request turned away: the old
/// refresh token is still in force. Of those, `400` and `401` are the
/// server rejecting the grant (RFC 6749 section 5.2): `refresh rejected
/// (http 400)` and `refresh rejected (http 401)`, kept apart so the status
/// reaches the `needs sign-in` alert (issue #2378);
/// the rest, a `429` among them, are `refresh failed`. A 5xx, another 2xx,
/// or any other code may follow a request the server acted on.
pub(super) fn refresh_status(code: u16) -> &'static str {
    match code {
        400 => reason::REFRESH_REJECTED,
        401 => reason::REFRESH_UNAUTHORIZED,
        300..=499 => reason::REFRESH_FAILED,
        _ => reason::REFRESH_NOT_SAVED,
    }
}

/// The most characters of the token server's `error` value kept (#3748).
pub const MAX_REFUSAL_ERROR: usize = 64;

/// Issue #3748: the token server's refusal of a refresh, kept beside the
/// unchanged reason: the HTTP status (400 or 401), the answer's `error`
/// value when it is a usable string, and the UTC time the answer was seen,
/// in epoch milliseconds. Nothing else of the answer is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    pub status: u16,
    pub error: Option<String>,
    pub at_ms: i64,
}

/// A refresh that failed: its fixed reason, and the server's refusal when
/// the server rejected the grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub why: &'static str,
    pub rejection: Option<Rejection>,
}

impl From<&'static str> for Refused {
    fn from(why: &'static str) -> Self {
        Self {
            why,
            rejection: None,
        }
    }
}

/// The [`Rejection`] for a refresh answered with `code`: `None` unless the
/// status is a rejection of the grant (400 or 401). The body is read up to
/// [`MAX_BODY`] and only its `error` value leaves this function. `at_ms` is
/// the time the answer was seen, on the read's clock.
fn rejection(code: u16, resp: ureq::Response, at_ms: i64) -> Option<Rejection> {
    if !reason::refresh_rejected(refresh_status(code)) {
        return None;
    }
    let error = body(resp).ok().and_then(|raw| refusal_error(&raw));
    Some(Rejection {
        status: code,
        error,
        at_ms,
    })
}

/// Issue #3748: the top-level `error` value of a refusal answer, kept only
/// when it is a JSON string. Only the characters RFC 6749 allows in `error`
/// are kept (printable ASCII but `"` and `\`), spaces at both ends are
/// trimmed and it is cut to [`MAX_REFUSAL_ERROR`]. An empty result, any other
/// value, an absent field or an unparseable body gives `None`. Every other
/// field is skipped by the parser and never stored.
pub fn refusal_error(raw: &[u8]) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Answer {
        error: Option<Value>,
    }
    // Only a JSON object: serde would also take an array by position.
    if raw.trim_ascii_start().first() != Some(&b'{') {
        return None;
    }
    let answer: Answer = serde_json::from_slice(raw).ok()?;
    let Some(Value::String(text)) = answer.error else {
        return None;
    };
    let allowed: String = text
        .chars()
        .filter(|c| matches!(c, ' '..='~') && !matches!(c, '"' | '\\'))
        .collect();
    let kept: String = allowed.trim().chars().take(MAX_REFUSAL_ERROR).collect();
    let kept = kept.trim_end();
    (!kept.is_empty()).then(|| kept.to_string())
}

/// A DNS resolver for `ureq` that gives up at `until`.
///
/// `ureq` 2 puts no deadline on the lookup (`connect_host` in its
/// `stream.rs`), and fixes the connect deadline before the lookup starts, so
/// a slow lookup would end as an I/O timeout, which [`post_failure`] cannot
/// tell from one after the request was written. Here `lookup` runs on its
/// own thread; if it has not answered by `until`, the resolver returns a
/// `TimedOut` error, which `ureq` reports as `ErrorKind::Dns`, and no byte
/// of the request is sent. A lookup given up on keeps its thread until the
/// system resolver returns; its answer is dropped.
///
/// `until` must be a real [`Instant`] (from `Instant::now()`), never one from
/// an injected [`Clock`]: the wait is measured against the real clock.
pub(super) fn bounded_lookup<L>(
    until: Instant,
    lookup: L,
) -> impl Fn(&str) -> std::io::Result<Vec<SocketAddr>> + Send + Sync + 'static
where
    L: Fn(&str) -> std::io::Result<Vec<SocketAddr>> + Send + Sync + Clone + 'static,
{
    move |netloc: &str| {
        let (tx, rx) = mpsc::channel();
        let name = netloc.to_owned();
        let lookup = lookup.clone();
        std::thread::Builder::new()
            .name("usage-dns".into())
            .spawn(move || {
                let _ = tx.send(lookup(&name));
            })?;
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(answer) => answer,
            Err(_) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "dns lookup timed out",
            )),
        }
    }
}

/// The system resolver, as `ureq` uses it.
pub(super) fn system_lookup(netloc: &str) -> std::io::Result<Vec<SocketAddr>> {
    netloc.to_socket_addrs().map(Iterator::collect)
}

fn timed_out(kind: std::io::ErrorKind) -> bool {
    matches!(
        kind,
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    )
}

/// The reason for a status other than 200.
fn status_reason(code: u16) -> &'static str {
    match code {
        401 => reason::HTTP_401,
        403 => reason::HTTP_403,
        429 => reason::HTTP_429,
        300..=399 => reason::HTTP_3XX,
        400..=499 => reason::HTTP_4XX,
        500..=599 => reason::HTTP_5XX,
        200..=299 => reason::UNPARSEABLE,
        _ => reason::TRANSPORT,
    }
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// One read: the profile directory whose login is used, the swap journals
/// that forbid a refresh while they exist, whether a refresh is allowed,
/// the stop flag that forbids a new refresh once set, the deadline for the
/// whole read and the time now.
pub(super) struct Request<'a> {
    pub(super) creds_dir: &'a Path,
    pub(super) journals: &'a [PathBuf],
    pub(super) allow_refresh: bool,
    /// `PROBE_CANCEL` in production; tests give their own flag.
    pub(super) cancel: &'a AtomicBool,
    /// The whole read, refresh included, ends within this time.
    pub(super) timeout: Duration,
    pub(super) now_ms: i64,
}

/// What a read takes from its surroundings (issue #2019): the clock its
/// deadline is measured on and the count of refreshes holding a lock.
/// [`read`] and the rotator use [`Ctx::system`]; tests pass their own
/// clock and counter to [`read_with`] and [`refresh_expired_noted`]. Real
/// socket timeouts stay real in production. Tests can supply an independent
/// transport guard or an in-process transport so virtual budgets never become
/// short real socket deadlines.
pub(super) struct Ctx<'a> {
    clock: &'a dyn Clock,
    refreshing: &'a AtomicUsize,
    #[cfg(test)]
    transport_guard: Option<Duration>,
    #[cfg(test)]
    transport: Option<&'a dyn TestTransport>,
    #[cfg(test)]
    pub(super) publish_retry: fn(std::fs::File, i64) -> io::Result<()>,
}

#[cfg(test)]
pub(super) trait TestTransport {
    fn send(
        &self,
        request: ureq::Request,
        payload: Option<&str>,
    ) -> Result<ureq::Response, Box<HttpError>>;
}

impl<'a> Ctx<'a> {
    /// A context with `clock` and the counter `refreshing`.
    #[cfg(test)]
    pub(super) fn new(clock: &'a dyn Clock, refreshing: &'a AtomicUsize, guard: Duration) -> Self {
        Self {
            clock,
            refreshing,
            transport_guard: Some(guard),
            transport: None,
            publish_retry: usage_retry::Held::publish,
        }
    }

    #[cfg(test)]
    pub(super) fn with_transport(mut self, transport: &'a dyn TestTransport) -> Self {
        self.transport = Some(transport);
        self
    }

    fn publish_retry(&self, record: std::fs::File, until: i64) -> io::Result<()> {
        #[cfg(test)]
        {
            (self.publish_retry)(record, until)
        }
        #[cfg(not(test))]
        usage_retry::Held::publish(record, until)
    }

    fn send(
        &self,
        request: ureq::Request,
        payload: Option<&str>,
    ) -> Result<ureq::Response, Box<HttpError>> {
        #[cfg(test)]
        if let Some(transport) = self.transport {
            return transport.send(request, payload);
        }
        match payload {
            Some(payload) => request.send_string(payload),
            None => request.call(),
        }
        .map_err(Box::new)
    }

    fn deadline(&self, timeout: Duration) -> Deadline<'a> {
        let deadline = Deadline::after(timeout, self.clock);
        #[cfg(test)]
        let deadline = Deadline {
            transport_guard: self.transport_guard,
            ..deadline
        };
        deadline
    }

    /// The real clock and the process-wide counter that
    /// `refreshes_in_progress` and [`wait_for_refreshes`] read (SR-9).
    pub(super) fn system() -> Ctx<'static> {
        Ctx {
            clock: &SystemClock,
            refreshing: &REFRESHING,
            #[cfg(test)]
            transport_guard: None,
            #[cfg(test)]
            transport: None,
            #[cfg(test)]
            publish_retry: usage_retry::Held::publish,
        }
    }
}

/// The end of one read, fixed when it starts. ureq's own `timeout` starts
/// again on every request, so each request is given only the time left:
/// the GET, the refresh POST and the second GET together take at most the
/// read's one deadline, not one deadline each.
#[derive(Clone, Copy)]
struct Deadline<'a> {
    start: Instant,
    end: Instant,
    clock: &'a dyn Clock,
    #[cfg(test)]
    transport_guard: Option<Duration>,
}

impl<'a> Deadline<'a> {
    /// Fails closed: a timeout too large to add ends the read at once.
    fn after(timeout: Duration, clock: &'a dyn Clock) -> Self {
        let now = clock.now();
        Self {
            start: now,
            end: now.checked_add(timeout).unwrap_or(now),
            clock,
            #[cfg(test)]
            transport_guard: None,
        }
    }

    /// Issue #3748: the wall time now, in epoch milliseconds, measured on
    /// the read's clock from `start_ms`, the wall time the read started at.
    fn wall_ms(self, start_ms: i64) -> i64 {
        let elapsed = self.clock.now().saturating_duration_since(self.start);
        start_ms.saturating_add(i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
    }

    /// The time left, or `timeout` once none is: no request starts then.
    fn left(self) -> Result<Duration, &'static str> {
        let left = self.end.saturating_duration_since(self.clock.now());
        if left.is_zero() {
            Err(reason::TIMEOUT)
        } else {
            Ok(left)
        }
    }

    /// Check the logical deadline even when a test gives blocking I/O a
    /// separate hang guard. Production always uses the remaining budget.
    fn transport_timeout(self) -> Result<Duration, &'static str> {
        let left = self.left()?;
        Ok(self.transport_step(left))
    }

    fn transport_step(self, step: Duration) -> Duration {
        #[cfg(test)]
        if let Some(guard) = self.transport_guard {
            return guard;
        }
        step
    }
}

/// A successful direct read (issue #1856): the windows, and the redacted
/// shape of `extra_usage` when usage credits are on. The answer's body
/// itself never leaves [`get_usage`].
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Direct {
    pub(super) report: UsageReport,
    pub(super) credits_on: Option<ExtraUsageShape>,
}

#[derive(Debug)]
pub(super) struct Failure {
    pub(super) why: &'static str,
    pub(super) retry_until_ms: Option<i64>,
    /// Issue #3728: the read was declined under a retry deadline saved before
    /// it ([`check_retry`]), so no request was sent. A 429 the server sent
    /// now leaves it `false`.
    pub(super) held: bool,
    /// Issue #3854: the token server rejected the login's refresh (400 or
    /// 401) in this read, and the read with its stored access token, which
    /// had not expired, then failed with `why`. A `claude` started for the
    /// login would send the same refresh token, so the caller gives the
    /// failure as the row and starts none.
    pub(super) refresh_rejected: bool,
}

impl From<&'static str> for Failure {
    fn from(why: &'static str) -> Self {
        Self {
            why,
            retry_until_ms: None,
            held: false,
            refresh_rejected: false,
        }
    }
}

impl Failure {
    fn declined(retry_until_ms: Option<i64>) -> Self {
        Self {
            why: reason::HTTP_429,
            retry_until_ms,
            held: false,
            refresh_rejected: false,
        }
    }

    /// Declined under the saved retry deadline `until`, with nothing sent.
    fn held(until: i64) -> Self {
        Self {
            held: true,
            ..Self::declined(Some(until))
        }
    }
}

fn retry_lock(parent: &Path, key: &usage_retry::Key) -> Result<usage_retry::Held, &'static str> {
    usage_retry::Held::take(parent, key).map_err(|err| {
        if err.kind() == io::ErrorKind::WouldBlock {
            reason::RETRY_BUSY
        } else {
            reason::RETRY_STATE
        }
    })
}

/// Keep the slot locked through dispatch and publication. Its last key may
/// refer to credentials that Claude has since replaced, so consult it before
/// considering the current key.
fn slot_retry(
    ep: &Endpoints,
    location: usage_retry::Location<'_>,
    now_ms: &impl Fn() -> i64,
) -> Result<usage_retry::Held, Failure> {
    let slot = retry_lock(
        location.parent,
        &usage_retry::Key::slot(&ep.api, location.slot),
    )?;
    if let Some(key) = slot.bound_key().map_err(|_| reason::RETRY_STATE)? {
        let previous = retry_lock(location.parent, &key)?;
        check_retry(&previous, now_ms)?;
    }
    Ok(slot)
}

fn check_retry(held: &usage_retry::Held, now_ms: &impl Fn() -> i64) -> Result<(), Failure> {
    let deadline = held.deadline(now_ms()).map_err(|_| reason::RETRY_STATE)?;
    match deadline {
        Some(until) => Err(Failure::held(until)),
        None => Ok(()),
    }
}

/// Check the server deadline when a caller already has a passive reading
/// or selected a mode that does not make the direct request.
pub(super) fn active_retry(
    ep: &Endpoints,
    creds_dir: &Path,
    location: usage_retry::Location<'_>,
    now_ms: impl Fn() -> i64,
) -> Result<Option<i64>, &'static str> {
    if !ep.usable() || !usage_retry::exists(location.parent).map_err(|_| reason::RETRY_STATE)? {
        return Ok(None);
    }
    let check = || -> Result<(), Failure> {
        let slot = slot_retry(ep, location, &now_ms)?;
        if let Ok(creds) = load(creds_dir) {
            let key = creds.retry_key(&ep.api);
            let held = retry_lock(location.parent, &key)?;
            let result = check_retry(&held, &now_ms);
            if result.is_err() {
                slot.bind(&key).map_err(|_| reason::RETRY_STATE)?;
            }
            result?;
        }
        Ok(())
    };
    match check() {
        Ok(()) => Ok(None),
        Err(Failure {
            retry_until_ms: Some(until),
            ..
        }) => Ok(Some(until)),
        Err(failure) => Err(failure.why),
    }
}

pub(super) fn cached(
    ep: &Endpoints,
    creds_dir: &Path,
    location: usage_retry::Location<'_>,
) -> Option<UsageReport> {
    cached_reading(ep, creds_dir, location).map(|(report, _)| report)
}

/// Issue #3726: the last reading of the login in `creds_dir` that a request
/// gave, matched on its current access token, and whether usage credits
/// were on in it. A new sign-in has a new token and finds nothing.
pub(super) fn cached_reading(
    ep: &Endpoints,
    creds_dir: &Path,
    location: usage_retry::Location<'_>,
) -> Option<(UsageReport, bool)> {
    let creds = load(creds_dir).ok()?;
    let slot = usage_retry::Key::slot(&ep.api, location.slot);
    let access = usage_retry::Key::new(&ep.api, creds.access.as_str());
    usage_retry::cached_reading(location.parent, &slot, &access)
}

/// The usage of the login in `req.creds_dir`. At most two GETs and one
/// refresh POST, all within `req.timeout` from the start of the read; a 429
/// is not retried and a redirect is not followed.
///
/// Issue #2271: the login is read before the endpoints are checked, so a
/// login with no token, or with an expired token and no refresh token, gets
/// that verdict (`no oauth token`, `no credentials file`, `no refresh token`)
/// even when the endpoints are unusable. Nothing is sent for any of them.
pub(super) fn read(
    ep: &Endpoints,
    req: &Request<'_>,
    location: usage_retry::Location<'_>,
) -> Result<Direct, Failure> {
    read_on(ep, req, &Ctx::system(), Some(location))
}

/// Direct transport and refresh tests that do not exercise shared state.
#[cfg(test)]
pub(super) fn read_with(
    ep: &Endpoints,
    req: &Request<'_>,
    ctx: &Ctx<'_>,
) -> Result<Direct, &'static str> {
    read_on(ep, req, ctx, None).map_err(|failure| failure.why)
}

pub(super) fn read_on(
    ep: &Endpoints,
    req: &Request<'_>,
    ctx: &Ctx<'_>,
    location: Option<usage_retry::Location<'_>>,
) -> Result<Direct, Failure> {
    read_loaded(ep, req, ctx, location, load(req.creds_dir), true)
}

/// Issue #3813: why [`read_stored`] gave no reading.
#[derive(Debug)]
pub(super) enum Stored {
    /// The stored access token cannot be used as it is, so nothing was
    /// sent: `token expired`, `no oauth token` or `no credentials file`.
    NotRefreshed(&'static str),
    /// The credentials could not be used, or the one request failed.
    Failed(Failure),
}

/// Never set: [`read_stored`] has no refresh for a stop request to forbid.
static NO_CANCEL: AtomicBool = AtomicBool::new(false);

/// Issue #3813: the usage of the login in `creds_dir`, read with the access
/// token stored there and nothing else. It takes no refresh flag, so it
/// never refreshes, never writes the credentials file and never takes
/// `.oauth_refresh.lock`. A token at or past its `expiresAt`, or no token at
/// all, is [`Stored::NotRefreshed`], decided before any retry state is
/// touched, and nothing is sent. Otherwise one `GET` is sent, under the
/// saved retry deadline as other direct reads are, and its answer is kept
/// out of the display cache.
pub(super) fn read_stored(
    ep: &Endpoints,
    creds_dir: &Path,
    timeout: Duration,
    now_ms: i64,
    location: usage_retry::Location<'_>,
) -> Result<Direct, Stored> {
    let creds = load_stored(creds_dir, now_ms)?;
    let req = Request {
        creds_dir,
        journals: &[],
        allow_refresh: false,
        cancel: &NO_CANCEL,
        timeout,
        now_ms,
    };
    read_loaded(ep, &req, &Ctx::system(), Some(location), Ok(creds), false).map_err(Stored::Failed)
}

/// The stored credentials in `creds_dir` when their access token can be
/// sent as it is; [`Stored::NotRefreshed`] when it is expired or absent.
fn load_stored(creds_dir: &Path, now_ms: i64) -> Result<Creds, Stored> {
    let creds = load(creds_dir).map_err(|why| match why {
        reason::NO_FILE | reason::NO_TOKEN => Stored::NotRefreshed(why),
        other => Stored::Failed(other.into()),
    })?;
    if expired_at(creds.expires_at_ms, now_ms) {
        return Err(Stored::NotRefreshed(reason::EXPIRED));
    }
    Ok(creds)
}

/// Issue #3849: why the access token stored in `creds_dir` cannot be used
/// as it is, the cause [`read_stored`] gives (`token expired`, `no oauth
/// token` or `no credentials file`); `None` when it can be, or when the file
/// is refused or not understood. It reads the file only: nothing is sent,
/// refreshed or written.
pub(super) fn stored_cause(creds_dir: &Path, now_ms: i64) -> Option<&'static str> {
    match load_stored(creds_dir, now_ms) {
        Err(Stored::NotRefreshed(cause)) => Some(cause),
        Ok(_) | Err(Stored::Failed(_)) => None,
    }
}

/// The body of [`read_on`], with the credentials already loaded. `cache`
/// keeps a successful answer for the display cache.
fn read_loaded(
    ep: &Endpoints,
    req: &Request<'_>,
    ctx: &Ctx<'_>,
    location: Option<usage_retry::Location<'_>>,
    creds: Result<Creds, &'static str>,
    cache: bool,
) -> Result<Direct, Failure> {
    let started = ctx.clock.now();
    let wall_now = || {
        let elapsed = ctx.clock.now().saturating_duration_since(started);
        req.now_ms
            .saturating_add(i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
    };
    let deadline = ctx.deadline(req.timeout);
    if !ep.usable() {
        // Preserve the account verdict when no refresh or network is possible.
        require_refresh_token(&creds?, req.now_ms)?;
        return Err(reason::TRANSPORT.into());
    }
    // A credential file caught mid-rewrite can still have a live slot
    // deadline. Check it before giving the caller a reason to fall back.
    let slot = if let Some(location) = location
        && (creds.is_ok()
            || usage_retry::exists(location.parent).map_err(|_| reason::RETRY_STATE)?)
    {
        Some(slot_retry(ep, location, &wall_now)?)
    } else {
        None
    };
    let result = read_with_slot(
        ep,
        req,
        ctx,
        location,
        slot.as_ref(),
        creds,
        cache,
        deadline,
        &wall_now,
    );
    // Issue #3726: a read that ends in a verdict on the login drops the
    // reading kept for it. Otherwise a fresh re-read that finds the login
    // signed out would leave its last good windows to be served as
    // `cached`, error-free, to the next caller within the age bound. A
    // failure that says nothing about the login (a timeout, a 5xx, a 429)
    // keeps it: the reading is still the login's last known usage.
    if let (Some(slot), Err(failure)) = (slot.as_ref(), &result)
        && evicts_reading(failure.why)
    {
        let _ = slot.forget_reading();
    }
    result
}

/// Issue #3726: whether a direct read that failed with `why` drops the
/// login's kept reading. These are the server's or the credentials file's
/// verdict on the login: the usage endpoint refused its token (`http 401`
/// or `http 403`, whatever a refresh then did), the token is past its
/// expiry with no refresh allowed, or only a fresh sign-in can renew it
/// ([`reason::needs_sign_in`]).
pub(super) fn evicts_reading(why: &str) -> bool {
    matches!(why, reason::HTTP_401 | reason::HTTP_403 | reason::EXPIRED)
        || reason::needs_sign_in(why)
}

/// The rest of [`read_loaded`], once the slot's retry state is held.
#[allow(clippy::too_many_arguments)]
fn read_with_slot(
    ep: &Endpoints,
    req: &Request<'_>,
    ctx: &Ctx<'_>,
    location: Option<usage_retry::Location<'_>>,
    slot: Option<&usage_retry::Held>,
    creds: Result<Creds, &'static str>,
    cache: bool,
    deadline: Deadline<'_>,
    wall_now: &impl Fn() -> i64,
) -> Result<Direct, Failure> {
    let creds = creds?;
    let take_retry = |key: &usage_retry::Key| -> Result<Option<usage_retry::Held>, Failure> {
        let Some((location, slot)) = location.zip(slot) else {
            return Ok(None);
        };
        let held = retry_lock(location.parent, key)?;
        slot.bind(key).map_err(|_| reason::RETRY_STATE)?;
        check_retry(&held, &wall_now)?;
        Ok(Some(held))
    };
    let key = creds.retry_key(&ep.api);
    let held = take_retry(&key)?;
    require_refresh_token(&creds, req.now_ms)?;
    let agent = agent(ep, req.timeout, deadline);
    let now_s = req.now_ms.div_euclid(1000);
    let usage = |creds: &Creds, held: Option<&usage_retry::Held>| {
        let result = get_usage(
            &agent,
            ep,
            &creds.access,
            now_s,
            deadline,
            ctx,
            held,
            &wall_now,
        );
        if let Some(slot) = slot {
            match &result {
                Ok(direct) if cache => {
                    let access = usage_retry::Key::new(&ep.api, creds.access.as_str());
                    let mut report = direct.report.clone();
                    report.observed_at = Some(wall_now().div_euclid(1000));
                    let _ = slot.cache_reading(&access, report, direct.credits_on.is_some());
                }
                // The endpoint refused this token, so its kept reading goes
                // now, whatever a refresh that follows does.
                Err(failure) if evicts_reading(failure.why) => {
                    let _ = slot.forget_reading();
                }
                _ => {}
            }
        }
        result
    };
    // `still_valid`: the stored access token has not expired, and the
    // endpoint has not refused it. Issue #3854: when the token server
    // rejects the refresh, usage is read with that token rather than
    // reporting the login as not signed in while its token still works.
    // The rejection is kept: a `401` for that token makes it final, and any
    // other failure is marked so that no `claude` is started for the login.
    let refresh_and_read = |held: Option<usage_retry::Held>, still_valid: bool| {
        let fresh = match refresh(ep, req, ctx, &creds.access, deadline, None) {
            Ok(fresh) => fresh,
            Err(why) if still_valid && reason::refresh_rejected(why) => {
                return match usage(&creds, held.as_ref()) {
                    Err(failure) if failure.why == reason::HTTP_401 => Err(why.into()),
                    Err(failure) => Err(Failure {
                        refresh_rejected: true,
                        ..failure
                    }),
                    read => read,
                };
            }
            Err(why) => return Err(why.into()),
        };
        let fresh_key = fresh.retry_key(&ep.api);
        if fresh_key == key {
            return usage(&fresh, held.as_ref());
        }
        // Another writer replaced the login while we took the refresh lock.
        drop(held);
        let fresh_held = take_retry(&fresh_key)?;
        usage(&fresh, fresh_held.as_ref())
    };
    let margin_ms = REFRESH_MARGIN_SECS * 1000;
    let due = expired_at(creds.expires_at_ms, req.now_ms.saturating_add(margin_ms));
    // Issue #3854: a refresh token past its recorded time limit is never
    // sent, here or after a usage `401`. [`require_refresh_token`] has
    // already ended an expired access token for it; one still inside the
    // margin is used as it is.
    let may_refresh = req.allow_refresh && !creds.refresh_ended(req.now_ms);
    let expired = expired_at(creds.expires_at_ms, req.now_ms);
    if due {
        if may_refresh {
            return refresh_and_read(held, !expired);
        }
        if expired {
            return Err(reason::EXPIRED.into());
        }
    }
    match usage(&creds, held.as_ref()) {
        Err(failure) if failure.why == reason::HTTP_401 && may_refresh => {
            refresh_and_read(held, false)
        }
        // Issue #3854: the endpoint refused the access token, and the
        // refresh token that could renew it is past its recorded limit.
        Err(failure) if failure.why == reason::HTTP_401 && creds.refresh_ended(req.now_ms) => {
            Err(reason::SIGN_IN_ENDED.into())
        }
        other => other,
    }
}

fn require_refresh_token(creds: &Creds, now_ms: i64) -> Result<(), &'static str> {
    // A plain comparison: a missing or non-integer `expiresAt` is `None` and
    // never counts as expired here.
    // Only an absent refresh token is a verdict; one that is there but
    // rejected is `unreadable credentials` and falls back to `claude`.
    let expired = expired_at(creds.expires_at_ms, now_ms);
    if creds.refresh.is_none() && expired {
        return Err(if creds.refresh_rejected {
            reason::UNREADABLE_CREDS
        } else {
            reason::NO_REFRESH_TOKEN
        });
    }
    // Issue #3854: an expired access token whose refresh token has passed
    // its recorded time limit cannot be renewed. Nothing is sent for it.
    if creds.sign_in_ended(now_ms) {
        return Err(reason::SIGN_IN_ENDED);
    }
    Ok(())
}

/// Issue #1886: the account the server reports for the login in
/// `creds_dir`, by one `GET /api/oauth/profile` with its OAuth token, within
/// `timeout`. Never refreshes and so never writes the login: a token at or
/// past its expiry is `token expired` and nothing is sent. The answer's body
/// never leaves this function; only the account it names does.
///
/// Issue #2378: a caller that may write the login renews an expired token
/// first, through [`refresh_expired_noted`], and then reads once more.
pub(super) fn account(
    ep: &Endpoints,
    creds_dir: &Path,
    timeout: Duration,
    now_ms: i64,
) -> Result<Account, &'static str> {
    account_with(ep, creds_dir, timeout, now_ms, &Ctx::system())
}

/// [`account`] with its deadline measured on `ctx.clock` and its one `GET`
/// sent through `ctx`, so a test can answer it with a stand-in server.
pub(super) fn account_with(
    ep: &Endpoints,
    creds_dir: &Path,
    timeout: Duration,
    now_ms: i64,
    ctx: &Ctx<'_>,
) -> Result<Account, &'static str> {
    let deadline = ctx.deadline(timeout);
    if !ep.usable() {
        return Err(reason::TRANSPORT);
    }
    let creds = load(creds_dir)?;
    if expired_at(creds.expires_at_ms, now_ms) {
        return Err(reason::EXPIRED);
    }
    let agent = agent(ep, timeout, deadline);
    let url = ep.profile_url();
    let req = agent
        .get(&url)
        .timeout(deadline.transport_timeout()?)
        .set("Authorization", &creds.access.header())
        .set("anthropic-beta", BETA)
        .set("Accept", "application/json");
    if !parsed_agrees(&req, &url) {
        return Err(reason::TRANSPORT);
    }
    let resp = match ctx.send(req, None) {
        Ok(resp) => resp,
        Err(e) => match *e {
            HttpError::Status(401, resp) => resp,
            _ => return Err(map_err(&e)),
        },
    };
    let status = resp.status();
    if status != 200 && status != 401 {
        return Err(status_reason(status));
    }
    let raw = body(resp)?;
    if status == 401 {
        return Err(identity_refusal(&raw));
    }
    let value: Value = serde_json::from_slice(&raw).map_err(|_| reason::UNPARSEABLE)?;
    Account::from_profile(&value).ok_or(reason::UNPARSEABLE)
}

/// Only the structured authentication error with the server's specific
/// nonrenewable time-limit sentence is conclusive. Body bytes never escape.
fn identity_refusal(raw: &[u8]) -> &'static str {
    let Ok(value) = serde_json::from_slice::<Value>(raw) else {
        return reason::HTTP_401;
    };
    let error = &value["error"];
    if error["type"].as_str() == Some("authentication_error")
        && error["message"].as_str().is_some_and(|message| {
            let message = message
                .strip_prefix("Failed to authenticate: ")
                .unwrap_or(message);
            let message = message.to_ascii_lowercase();
            let sentence = "this login reached its time limit and cannot be renewed";
            message == sentence || message.starts_with(&format!("{sentence}."))
        })
    {
        reason::SIGN_IN_ENDED
    } else {
        reason::HTTP_401
    }
}

/// Issue #1753 (R1): refreshes the login in `req.creds_dir` once, under
/// Claude's `.oauth_refresh.lock`, only when its token is at or past its
/// `expiresAt`, with the deadline measured on `ctx.clock` and the refresh
/// counted in `ctx.refreshing`. `Ok(false)`: the token has not expired and
/// nothing was sent or written. `Ok(true)`: the file now holds a fresh
/// token, written by this call or by Claude meanwhile. Every refusal of
/// [`read`]'s refresh applies: a pending swap journal, a directory others
/// can write, or less than the refresh budget left. No usage or identity
/// request is made here; the caller reads the refreshed login's identity
/// afresh. Issue #3748: the token server's refusal is kept beside the
/// reason. A refresh the server rejects with 400 or 401 gives a
/// [`Rejection`]; every other failure gives none.
pub(super) fn refresh_expired_noted(
    ep: &Endpoints,
    req: &Request<'_>,
    ctx: &Ctx<'_>,
) -> Result<bool, Refused> {
    let deadline = ctx.deadline(req.timeout);
    let creds = load(req.creds_dir)?;
    // Expiry first: a token that has not expired needs no endpoint, so
    // unusable endpoints must not be reported as a failed refresh.
    if !expired_at(creds.expires_at_ms, req.now_ms) {
        return Ok(false);
    }
    if !ep.usable() {
        return Err(reason::TRANSPORT.into());
    }
    if !req.allow_refresh {
        return Err(reason::EXPIRED.into());
    }
    let mut rejection = None;
    match refresh(ep, req, ctx, &creds.access, deadline, Some(&mut rejection)) {
        Ok(_) => Ok(true),
        Err(why) => Err(Refused { why, rejection }),
    }
}

/// Issue #3988, point 4: [`refresh_expired_noted`] made `lead_ms` early.
/// The login in `req.creds_dir` (the host folder) is renewed when its
/// `expiresAt` is at or before `req.now_ms + lead_ms`. Claude's
/// `.oauth_refresh.lock` is taken in `also_locked` (the linked fallback's
/// folder) before the one in `req.creds_dir`, so a session on either folder
/// waits, and the new file is renamed over the host path, which the link in
/// `also_locked` names. Claude's `.storage-write.lock` is taken in both
/// folders too, as the link's move in, move away and put back take it, so a
/// sign-in write that takes only that lock cannot rename at the host path
/// while this renewal does. Every lock is taken without waiting; one already
/// held refuses with `refresh busy`. Every refusal of
/// [`refresh_expired_noted`] applies, and a fallback folder others can write
/// is refused.
pub(super) fn refresh_due_ahead(
    ep: &Endpoints,
    req: &Request<'_>,
    ctx: &Ctx<'_>,
    lead_ms: i64,
    also_locked: &Path,
) -> Result<bool, Refused> {
    let deadline = ctx.deadline(req.timeout);
    let creds = load(req.creds_dir)?;
    if !expired_at(creds.expires_at_ms, req.now_ms.saturating_add(lead_ms)) {
        return Ok(false);
    }
    if !ep.usable() {
        return Err(reason::TRANSPORT.into());
    }
    if !req.allow_refresh {
        return Err(reason::EXPIRED.into());
    }
    if !dir_private(also_locked) {
        return Err(reason::REFRESH_REFUSED.into());
    }
    let _also = Held::take(also_locked, req.cancel, ctx.refreshing)?;
    let _also_storage = StorageHeld::take(also_locked)?;
    let _host_storage = StorageHeld::take(req.creds_dir)?;
    // Issue #3988: the cycle saw the link standing before these locks. A
    // renewal in the fallback's folder in that gap replaced the link with
    // its own file and spent the refresh token the host file still holds;
    // that file is the next put back's, and nothing is sent now.
    if !super::rotate::swap_check::credit_linked(&also_locked.join(CREDS)) {
        return Err(reason::REFRESH_BUSY.into());
    }
    let mut rejection = None;
    match refresh(ep, req, ctx, &creds.access, deadline, Some(&mut rejection)) {
        Ok(_) => Ok(true),
        Err(why) => Err(Refused { why, rejection }),
    }
}

/// Issue #2378: the `expiresAt` (epoch milliseconds) the login in
/// `creds_dir` records, for an alert to show; `None` when the file cannot be
/// read or holds none. Nothing else of the file leaves this function.
pub(super) fn recorded_expiry(creds_dir: &Path) -> Option<i64> {
    load(creds_dir).ok()?.expires_at_ms
}

/// Issue #1962: whether the token in `creds_dir` is at or past its expiry, so a
/// `--dry-run` can say that a real cycle would refresh it. Sends nothing.
pub(super) fn expired(creds_dir: &Path, now_ms: i64) -> bool {
    load(creds_dir).is_ok_and(|c| expired_at(c.expires_at_ms, now_ms))
}

/// The connect and read step of the `GET` agent for a read of `timeout`:
/// a second under the timeout, from [`MIN_STEP`] to [`MAX_STEP`].
pub(super) fn get_step(timeout: Duration) -> Duration {
    MAX_STEP
        .min(timeout.saturating_sub(Duration::from_secs(1)))
        .max(MIN_STEP)
}

/// The connect and read step of a refresh POST sent with `left` of the read
/// to go: all of it, up to [`MAX_STEP`]. Never cut down to [`get_step`], so a
/// short probe deadline does not abandon a refresh the budget admitted.
pub(super) fn post_step(left: Duration) -> Duration {
    left.min(MAX_STEP)
}

/// The agent for the `GET`s. Its DNS lookups end once the time left on the
/// read's deadline has passed in real time; with none left they end at once,
/// and the caller's own check of [`Deadline::left`] sends no request then.
fn agent(ep: &Endpoints, timeout: Duration, deadline: Deadline<'_>) -> ureq::Agent {
    let left = deadline.transport_timeout().unwrap_or_default();
    let now = Instant::now();
    agent_builder(
        ep,
        deadline.transport_step(timeout),
        deadline.transport_step(get_step(timeout)),
    )
    .resolver(bounded_lookup(
        now.checked_add(left).unwrap_or(now),
        system_lookup,
    ))
    .build()
}

fn agent_builder(ep: &Endpoints, timeout: Duration, step: Duration) -> ureq::AgentBuilder {
    ureq::AgentBuilder::new()
        .timeout_connect(step)
        .timeout_read(step)
        .timeout_write(step)
        .timeout(timeout)
        .redirects(0)
        .https_only(ep.https_only())
        .user_agent(USER_AGENT)
}

/// At most [`MAX_BODY`] bytes of a 200 answer; a longer one is unparseable.
fn body(resp: ureq::Response) -> Result<Vec<u8>, &'static str> {
    let mut buf = Vec::new();
    match resp.into_reader().take(MAX_BODY + 1).read_to_end(&mut buf) {
        Ok(_) if buf.len() as u64 > MAX_BODY => Err(reason::UNPARSEABLE),
        Ok(_) => Ok(buf),
        Err(io) if timed_out(io.kind()) => Err(reason::TIMEOUT),
        Err(_) => Err(reason::TRANSPORT),
    }
}

#[allow(clippy::too_many_arguments)]
fn get_usage(
    agent: &ureq::Agent,
    ep: &Endpoints,
    token: &Token,
    now_s: i64,
    deadline: Deadline<'_>,
    ctx: &Ctx<'_>,
    held: Option<&usage_retry::Held>,
    wall_now: &impl Fn() -> i64,
) -> Result<Direct, Failure> {
    let url = ep.usage_url();
    let req = agent
        .get(&url)
        .set("Authorization", &token.header())
        .set("anthropic-beta", BETA)
        .set("Accept", "application/json");
    if !parsed_agrees(&req, &url) {
        return Err(reason::TRANSPORT.into());
    }
    // Check the budget before creating a durable in-flight marker. If its
    // sync takes the remaining time, clear it without sending the request.
    deadline.transport_timeout()?;
    let record = held
        .map(usage_retry::Held::begin)
        .transpose()
        .map_err(|_| reason::RETRY_STATE)?;
    let response = deadline.transport_timeout().and_then(|timeout| {
        match ctx.send(req.timeout(timeout), None) {
            Ok(resp) => Ok(resp),
            Err(err) => match *err {
                HttpError::Status(429, resp) => Ok(resp),
                _ => Err(map_err(&err)),
            },
        }
    });
    let declined = response.as_ref().ok().filter(|resp| resp.status() == 429);
    let retry_until_ms = declined.and_then(|resp| {
        resp.header("Retry-After")
            .and_then(|value| usage_retry::deadline(value, wall_now()))
    });
    if let Some((held, record)) = held.zip(record) {
        match retry_until_ms {
            Some(until) => ctx.publish_retry(record, until).map_err(|_| Failure {
                why: reason::RETRY_NOT_SAVED,
                retry_until_ms,
                held: false,
                refresh_rejected: false,
            })?,
            None => held.clear().map_err(|_| reason::RETRY_STATE)?,
        }
    }
    if declined.is_some() {
        return Err(Failure::declined(retry_until_ms));
    }
    let resp = response?;
    if resp.status() != 200 {
        return Err(status_reason(resp.status()).into());
    }
    let raw = body(resp)?;
    let value: Value = serde_json::from_slice(&raw).map_err(|_| reason::UNPARSEABLE)?;
    match parse_limits(&value, now_s) {
        Limits::Report { report, credits_on } => Ok(Direct { report, credits_on }),
        Limits::CreditsOn => Err(reason::CREDITS_ON.into()),
        Limits::Unparseable => Err(reason::UNPARSEABLE.into()),
    }
}

// ---------------------------------------------------------------------------
// Refresh
// ---------------------------------------------------------------------------

/// Refreshes holding or about to take a lock right now, in this process.
#[cfg(test)]
pub(super) fn refreshes_in_progress() -> usize {
    REFRESHING.load(Ordering::SeqCst)
}

/// The process-wide refresh count itself, for a test that waits on it with a
/// clock of its own (issue #2019).
#[cfg(test)]
pub(super) fn refresh_counter() -> &'static AtomicUsize {
    &REFRESHING
}

/// Waits up to `limit` for every refresh in progress to release its lock;
/// whether none is left.
pub(super) fn wait_for_refreshes(limit: Duration) -> bool {
    wait_for_refreshes_on(&REFRESHING, limit, &SystemClock)
}

/// [`wait_for_refreshes`] on any counter and clock (issue #2019): `true` once
/// `counter` is 0, `false` once `limit` has passed on `clock` with refreshes
/// still running. A counter already at 0 returns without sleeping. Between
/// checks it sleeps [`POLL`] on `clock`. A `limit` too large to add to the
/// clock's present has no end.
pub(crate) fn wait_for_refreshes_on(
    counter: &AtomicUsize,
    limit: Duration,
    clock: &dyn Clock,
) -> bool {
    let deadline = clock.now().checked_add(limit);
    while counter.load(Ordering::SeqCst) > 0 {
        if deadline.is_some_and(|end| clock.now() >= end) {
            return false;
        }
        clock.sleep(POLL);
    }
    true
}

/// Claude's refresh lock in one directory, taken by this process. Dropping
/// it removes the lock, only if it is still the one created here, and takes
/// the refresh off the counter it was added to.
struct Held<'a> {
    dir: &'a Path,
    ino: u64,
    refreshing: &'a AtomicUsize,
}

impl<'a> Held<'a> {
    /// SR-9: the count goes up before `cancel` is read, and a stopping
    /// rotator sets `cancel` before it waits for the count to reach zero
    /// (both `SeqCst`). Either the rotator sees this refresh and waits for
    /// it, or this refresh sees the stop and takes no lock. Every change to
    /// the count is made on `refreshing`, the one counter of this read.
    fn take(
        dir: &'a Path,
        cancel: &AtomicBool,
        refreshing: &'a AtomicUsize,
    ) -> Result<Self, &'static str> {
        refreshing.fetch_add(1, Ordering::SeqCst);
        if cancel.load(Ordering::SeqCst) {
            refreshing.fetch_sub(1, Ordering::SeqCst);
            return Err(reason::REFRESH_BUSY);
        }
        match take_refresh_lock_at(dir) {
            Ok(ino) => Ok(Self {
                dir,
                ino,
                refreshing,
            }),
            Err(e) => {
                refreshing.fetch_sub(1, Ordering::SeqCst);
                Err(if e.kind() == std::io::ErrorKind::AlreadyExists {
                    reason::REFRESH_BUSY
                } else {
                    reason::REFRESH_REFUSED
                })
            }
        }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        // A lock that is no longer ours is left alone; one that is ours
        // but cannot be removed is reported by the release itself.
        release_refresh_lock_at(self.dir, self.ino);
        self.refreshing.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Claude's write lock for its sign-in store, per config folder.
pub(crate) const STORAGE_LOCK: &str = ".storage-write.lock";

/// Issue #3988: Claude's `.storage-write.lock` in one folder, taken with a
/// non-blocking `mkdir` as Claude takes it, and removed on drop only while
/// it is still the directory this guard made.
struct StorageHeld<'a> {
    dir: &'a Path,
    ino: u64,
}

impl<'a> StorageHeld<'a> {
    fn take(dir: &'a Path) -> Result<Self, &'static str> {
        let path = dir.join(STORAGE_LOCK);
        let mut b = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        match b.create(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(reason::REFRESH_BUSY);
            }
            Err(_) => return Err(reason::REFRESH_REFUSED),
        }
        match std::fs::symlink_metadata(&path) {
            Ok(m) => Ok(Self { dir, ino: m.ino() }),
            Err(_) => {
                let _ = std::fs::remove_dir(&path);
                Err(reason::REFRESH_REFUSED)
            }
        }
    }
}

impl Drop for StorageHeld<'_> {
    fn drop(&mut self) {
        let path = self.dir.join(STORAGE_LOCK);
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir() && m.ino() == self.ino)
            && let Err(e) = std::fs::remove_dir(&path)
        {
            eprintln!(
                "warning: could not remove {} ({e}); remove it so Claude can save its sign-in",
                path.display()
            );
        }
    }
}

/// SR-6: the directory is a real directory of the user's own that no one
/// else can write.
fn dir_private(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir)
        .is_ok_and(|m| m.is_dir() && m.uid() == euid() && !dir_writable_by_others(dir, &m))
}

fn journal_present(journals: &[PathBuf]) -> bool {
    journals
        .iter()
        .any(|j| std::fs::symlink_metadata(j).is_ok())
}

/// A usable access token for `req.creds_dir` other than `used`: Claude's,
/// when it refreshed the login since it was read, or a new one from the
/// token endpoint, saved back before it is used.
fn refresh(
    ep: &Endpoints,
    req: &Request<'_>,
    ctx: &Ctx<'_>,
    used: &Token,
    deadline: Deadline<'_>,
    rejected: Option<&mut Option<Rejection>>,
) -> Result<Creds, &'static str> {
    if !dir_private(req.creds_dir) {
        return Err(reason::REFRESH_REFUSED);
    }
    if journal_present(req.journals) {
        return Err(reason::REFRESH_BUSY);
    }
    let _held = Held::take(req.creds_dir, req.cancel, ctx.refreshing)?;
    // Both checks again under the lock: the first pair only saves a
    // `mkdir` in a directory that would be refused anyway (SR-6).
    if !dir_private(req.creds_dir) {
        return Err(reason::REFRESH_REFUSED);
    }
    if journal_present(req.journals) {
        return Err(reason::REFRESH_BUSY);
    }
    let mut current = load(req.creds_dir)?;
    if !current.access.same(used) {
        return Ok(current);
    }
    // Issue #2378: an absent refresh token for an access token that has
    // expired is a verdict on the login. One that is there but rejected, or
    // absent while the access token is still valid, says nothing final.
    let Some(old_refresh) = current.refresh.as_ref() else {
        let expired = expired_at(current.expires_at_ms, req.now_ms);
        return Err(if expired && !current.refresh_rejected {
            reason::NO_REFRESH_TOKEN
        } else {
            reason::REFRESH_FAILED
        });
    };
    // SR-10: a refresh can retire the old refresh token, so it is sent only
    // when the result can be saved.
    let temp = PrivateTemp::create(req.creds_dir, CREDS).map_err(|_| reason::REFRESH_REFUSED)?;
    let url = ep.token_url();
    // No POST starts with less than REFRESH_BUDGET of the read left: a
    // refresh sent then could retire the old refresh token and not be
    // answered in time to save the new one. The POST gets its own agent so
    // that its connect and read steps are not cut below the budget by a
    // short probe deadline; it still ends by the read's deadline, and an
    // answer that misses it is reported as `refresh not saved` below.
    let left = deadline.left()?;
    if left < REFRESH_BUDGET {
        return Err(reason::TIMEOUT);
    }
    // The DNS lookup ends at least MIN_STEP before the connect deadline,
    // which `ureq` fixes before the lookup starts, so a slow lookup is
    // `ErrorKind::Dns` (`refresh failed`, nothing sent) and never the
    // connect deadline's I/O timeout.
    let step = deadline.transport_step(post_step(left));
    let dns = bounded_lookup(
        Instant::now() + step.saturating_sub(MIN_STEP),
        system_lookup,
    );
    let transport_timeout = deadline.transport_step(left);
    let post = agent_builder(ep, transport_timeout, step)
        .resolver(dns)
        .build()
        .post(url)
        .timeout(transport_timeout)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .set("anthropic-beta", BETA);
    if !parsed_agrees(&post, url) {
        return Err(reason::REFRESH_FAILED);
    }
    let payload = json!({
        "grant_type": "refresh_token",
        "refresh_token": old_refresh.as_str(),
        "client_id": CLIENT_ID,
    });
    // From here on the request may have reached the token server, which can
    // retire the old refresh token as soon as it answers. The POST still ends
    // at the read's deadline, so an answer can arrive too late to be read.
    // Every failure that can follow a sent request is therefore
    // `refresh not saved`, which tells the user to log in again; only a
    // failure that provably came before the request was written, or a 3xx or
    // 4xx status the server turned it away with, is `refresh failed`.
    // Issue #3748: a 400 or 401 keeps the answer's `error` value, and only
    // that, when the caller asks for it. ureq gives a 4xx as an error.
    let resp = match ctx.send(post, Some(&payload.to_string())) {
        Ok(resp) => resp,
        Err(e) => {
            let why = post_failure(&e);
            if let Some(newer) = replaced_meanwhile(req.creds_dir, used, why) {
                return Ok(newer);
            }
            if let (Some(slot), HttpError::Status(code, resp)) = (rejected, *e) {
                *slot = rejection(code, resp, deadline.wall_ms(req.now_ms));
            }
            return Err(why);
        }
    };
    if resp.status() != 200 {
        let code = resp.status();
        let why = refresh_status(code);
        if let Some(newer) = replaced_meanwhile(req.creds_dir, used, why) {
            return Ok(newer);
        }
        if let Some(slot) = rejected {
            *slot = rejection(code, resp, deadline.wall_ms(req.now_ms));
        }
        return Err(why);
    }
    // A 200 means the server issued new tokens; an answer that cannot be
    // used leaves the login with a refresh token that may be retired.
    let raw = body(resp).map_err(|_| reason::REFRESH_NOT_SAVED)?;
    let answer: Value = serde_json::from_slice(&raw).map_err(|_| reason::REFRESH_NOT_SAVED)?;
    let fresh = answer
        .get("access_token")
        .and_then(Value::as_str)
        .and_then(Token::parse)
        .ok_or(reason::REFRESH_NOT_SAVED)?;
    let lifetime = answer
        .get("expires_in")
        .and_then(expires_in)
        .ok_or(reason::REFRESH_NOT_SAVED)?;
    // Issue #3854: the new refresh token's time limit, when the answer gives
    // one. Without it, a refresh token the answer replaced loses the old
    // limit (which belonged to the token it replaced, and would otherwise end
    // a working login), and one it kept keeps its limit.
    let refresh_lifetime = answer
        .get("refresh_token_expires_in")
        .filter(|v| v.is_i64() || v.is_u64())
        .and_then(Value::as_i64)
        .filter(|s| *s > 0);
    let next_refresh = match answer.get("refresh_token") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .and_then(Token::parse)
                .ok_or(reason::REFRESH_NOT_SAVED)?,
        ),
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let expires_at = lifetime
        .checked_mul(1000)
        .and_then(|ms| now_ms.checked_add(ms))
        .ok_or(reason::REFRESH_NOT_SAVED)?;
    let previous_key = next_refresh
        .as_ref()
        .filter(|next| !next.same(old_refresh))
        .map(|_| current.retry_key(&ep.api));
    // The answer replaced the refresh token with a different one.
    let rotated = previous_key.is_some();
    let Some(oauth) = current
        .whole
        .get_mut("claudeAiOauth")
        .and_then(Value::as_object_mut)
    else {
        return Err(reason::REFRESH_NOT_SAVED);
    };
    oauth.insert("accessToken".into(), Value::from(fresh.as_str()));
    oauth.insert("expiresAt".into(), Value::from(expires_at));
    let refresh_ends_at = refresh_lifetime
        .and_then(|s| s.checked_mul(1000))
        .and_then(|ms| now_ms.checked_add(ms));
    if let Some(ends_at) = refresh_ends_at {
        oauth.insert(REFRESH_ENDS_AT.into(), Value::from(ends_at));
    } else if rotated {
        oauth.remove(REFRESH_ENDS_AT);
    }
    if let Some(r) = &next_refresh {
        oauth.insert("refreshToken".into(), Value::from(r.as_str()));
    }
    // Commit the key and the new tokens together. In-flight probes and
    // deadlines then refer to the same files before and after the refresh.
    if let Some(key) = previous_key {
        let scope = usage_retry::Key::new(&ep.api, "");
        let mut keys = match oauth.remove(RETRY_KEYS) {
            Some(Value::Object(keys)) => keys,
            _ => serde_json::Map::new(),
        };
        keys.insert(scope.as_str().into(), Value::from(key.as_str()));
        oauth.insert(RETRY_KEYS.into(), Value::Object(keys));
    }
    let bytes = serde_json::to_vec_pretty(&current.whole).map_err(|_| reason::REFRESH_NOT_SAVED)?;
    temp.commit(&bytes).map_err(|_| reason::REFRESH_NOT_SAVED)?;
    current.access = fresh;
    if refresh_ends_at.is_some() || rotated {
        current.refresh_ends_at_ms = refresh_ends_at;
    }
    if next_refresh.is_some() {
        current.refresh = next_refresh;
    }
    Ok(current)
}

/// Issue #3854: after the token server rejected a refresh (`why` is
/// [`reason::refresh_rejected`]), the login as it is on file now, when a
/// writer that does not take our lock (a live `claude`) put a different
/// access token there while the POST was out. The rejection was then of the
/// refresh token it retired, which says nothing about the login, and the
/// caller reads with the newer token, as it does when the file changed
/// before the POST. Any other failure, or an unchanged file, is `None`.
fn replaced_meanwhile(creds_dir: &Path, used: &Token, why: &str) -> Option<Creds> {
    if !reason::refresh_rejected(why) {
        return None;
    }
    load(creds_dir).ok().filter(|now| !now.access.same(used))
}

#[cfg(test)]
mod transport_deadline_tests {
    use super::*;
    use crate::test_support::virtual_clock::VirtualClock;

    #[test]
    fn transport_guard_is_independent_but_never_admits_a_spent_logical_budget() {
        let clock = VirtualClock::new();
        let counter = AtomicUsize::new(0);
        let budget = Duration::from_secs(5);
        let guard = Duration::from_secs(120);
        let deadline = Ctx::new(&clock, &counter, guard).deadline(budget);
        assert_eq!(deadline.transport_timeout(), Ok(guard));
        assert_eq!(deadline.transport_step(get_step(budget)), guard);
        assert_eq!(deadline.transport_step(post_step(budget)), guard);
        clock.advance(Duration::from_secs(4));
        assert_eq!(deadline.left(), Ok(Duration::from_secs(1)));
        assert_eq!(deadline.transport_timeout(), Ok(guard));
        clock.advance(Duration::from_secs(1));
        assert_eq!(deadline.transport_timeout(), Err(reason::TIMEOUT));
    }

    #[test]
    fn system_transport_keeps_production_steps_and_remaining_budget() {
        let clock = VirtualClock::new();
        let budget = Duration::from_secs(5);
        // No test override: the same Deadline constructor account() and the
        // system context use, with a controlled clock for exact assertions.
        let deadline = Deadline::after(budget, &clock);
        assert_eq!(Ctx::system().transport_guard, None);
        assert_eq!(
            deadline.transport_step(get_step(budget)),
            Duration::from_secs(4)
        );
        assert_eq!(deadline.transport_step(post_step(budget)), budget);
        clock.advance(Duration::from_secs(4));
        assert_eq!(deadline.transport_timeout(), Ok(Duration::from_secs(1)));
    }

    #[test]
    fn system_context_uses_the_process_wide_refresh_counter() {
        assert!(std::ptr::eq(Ctx::system().refreshing, refresh_counter()));
    }
}
