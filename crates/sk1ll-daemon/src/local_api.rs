//! The daemon's local API: HTTP/1.1 + JSON on its Unix domain socket, or
//! on an engine in the client's own process when no daemon runs
//! ([`crate::local`]), with the same requests. [`endpoints`] declares every
//! endpoint once: its method, route, what its URL carries and its request
//! and response types. The daemon's router serves each declaration, and
//! [`Client::call`](crate::client::Client::call) sends it.
//!
//! `POST /join` is for a machine that was removed (or whose token the server
//! rejects): the daemon joins again and then restarts itself in place with
//! the new credentials, so the socket goes away for a moment.
//!
//! The socket's directory must be ours and mode 0700, and connections from
//! other users are refused.
//!
//! Server pass-throughs (the daemon adds its machine token; 503 while the
//! server is unreachable) carry the server's bodies (`sk1ll-proto`): see
//! [`endpoints`].
//!
//! Every request carries [`API_HEADER`]; a daemon of another [`API_VERSION`]
//! answers 426 and says to restart it.
//!
//! Errors are [`ErrorBody`] with a 4xx/5xx status. A request with no body
//! ([`Endpoint::Req`] is `()`) sends none on GET and DELETE, and `null` on
//! POST and PUT; a response of `()` is a 204.
//!
//! The daemon runs without the user's shell environment, so the client reads
//! the variables that point a tool at another config directory
//! ([`HOME_VARS`](sk1ll_core::machine::HOME_VARS)) and sends them with `~` expanded against its own home
//! ([`HarnessCandidatesRequest::from_env`]); the engine derives the preset
//! instances and their names (ADR 0009).

pub mod endpoints;
mod types;

pub use hyper::Method;
use serde::Serialize;
pub use types::*;

/// The version of this local API. Bump it on any change an older daemon or
/// client would misread; additive fields with serde defaults don't need one.
pub const API_VERSION: u32 = 4;

/// Request header carrying the client's [`API_VERSION`]. A daemon refuses a
/// request that names another version (426); one without it is accepted.
pub const API_HEADER: &str = "sk1ll-api";

/// One endpoint of the local API, declared in [`endpoints`]: a zero-sized
/// type the router registers its handler against and the client sends.
pub trait Endpoint {
    const METHOD: Method;
    /// The router's path, a `{name}` segment for each path parameter.
    const ROUTE: &'static str;
    /// What the URL carries: the path parameters in order (`()`, `&str`,
    /// `(&str, &str)`, `i64`), or a query (see [`Url`]).
    type Path<'a>: Url;
    /// The JSON body.
    type Req: Serialize;
    /// The JSON response; [`EventStream`] for the one endpoint that
    /// streams, which [`Client::call`](crate::client::Client::call) can't send.
    type Resp;

    /// The request's path and query.
    fn path(path: Self::Path<'_>) -> String {
        path.url(Self::ROUTE)
    }
}

/// The response of [`endpoints::Events`]: a stream of [`Event`]s that never
/// ends while the daemon runs, read with
/// [`Client::events`](crate::client::Client::events). It is no JSON value, so
/// [`Client::call`](crate::client::Client::call) refuses it at compile time.
#[derive(Debug, Clone, Copy)]
pub struct EventStream;

/// A declared endpoint, as [`endpoints::ALL`] lists it.
#[derive(Debug, Clone)]
pub struct Route {
    pub name: &'static str,
    pub method: Method,
    pub route: &'static str,
}

/// What a request's URL carries besides its route: the path parameters,
/// each percent-encoded into its `{name}` segment in order, or a query
/// appended to the route.
pub trait Url {
    fn url(&self, route: &str) -> String;
}

impl Url for () {
    fn url(&self, route: &str) -> String {
        fill(route, &[])
    }
}

impl Url for &str {
    fn url(&self, route: &str) -> String {
        fill(route, &[self])
    }
}

impl Url for (&str, &str) {
    fn url(&self, route: &str) -> String {
        fill(route, &[self.0, self.1])
    }
}

impl Url for i64 {
    fn url(&self, route: &str) -> String {
        fill(route, &[&self.to_string()])
    }
}

impl Url for Fresh {
    fn url(&self, route: &str) -> String {
        query(route, &[("fresh", self.fresh.then_some("true"))])
    }
}

impl Url for &ItemQuery {
    fn url(&self, route: &str) -> String {
        query(route, &[("item", Some(&self.item))])
    }
}

impl Url for &ExplainQuery {
    fn url(&self, route: &str) -> String {
        query(route, &[("item", Some(&self.item)), ("harness", self.harness.as_deref())])
    }
}

impl Url for &SearchQuery {
    fn url(&self, route: &str) -> String {
        query(route, &[("q", Some(&self.q))])
    }
}

impl Url for &ItemsQuery {
    fn url(&self, route: &str) -> String {
        query(route, &[("items", Some(&self.items))])
    }
}

impl Url for &ContentQuery {
    fn url(&self, route: &str) -> String {
        query(route, &content_query(self))
    }
}

impl Url for &FileQuery {
    fn url(&self, route: &str) -> String {
        let mut params = content_query(&self.content);
        params.push(("path", Some(&self.path)));
        query(route, &params)
    }
}

impl Url for (&str, UpdateImportQuery) {
    fn url(&self, route: &str) -> String {
        query(&fill(route, &[self.0]), &[("force", self.1.force.then_some("true"))])
    }
}

impl Url for (&str, &ImportChangesQuery) {
    fn url(&self, route: &str) -> String {
        query(&fill(route, &[self.0]), &[("upstream", self.1.upstream.as_deref())])
    }
}

impl Url for SyncPreviewQuery {
    fn url(&self, route: &str) -> String {
        query(route, &[("force", self.force.then_some("true"))])
    }
}

impl Url for &LogQuery {
    fn url(&self, route: &str) -> String {
        let (before, limit) = (self.before.map(|b| b.to_string()), self.limit.map(|l| l.to_string()));
        let params = [
            ("machine", self.machine.as_deref()),
            ("harness", self.harness.as_deref()),
            ("author", self.author.as_deref()),
            ("item", self.item.as_deref()),
            ("before", before.as_deref()),
            ("limit", limit.as_deref()),
        ];
        query(route, &params)
    }
}

fn content_query(q: &ContentQuery) -> Vec<(&'static str, Option<&str>)> {
    vec![("item", Some(&q.item)), ("hash", q.hash.as_deref()), ("harness", q.harness.as_deref())]
}

/// `route` with each `{name}` segment replaced by the next of `params`,
/// percent-encoded.
fn fill(route: &str, params: &[&str]) -> String {
    let mut params = params.iter();
    let filled = route
        .split('/')
        .map(|segment| {
            if segment.starts_with('{') && segment.ends_with('}') {
                encode(params.next().unwrap_or_else(|| panic!("{route}: a path parameter is missing")))
            } else {
                segment.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/");
    assert!(params.next().is_none(), "{route}: too many path parameters");
    filled
}

/// `path` with the query of the `params` that have a value, percent-encoded.
fn query(path: &str, params: &[(&str, Option<&str>)]) -> String {
    let pairs: Vec<String> =
        params.iter().filter_map(|(key, value)| Some(format!("{key}={}", encode((*value)?)))).collect();
    if pairs.is_empty() { path.to_string() } else { format!("{path}?{}", pairs.join("&")) }
}

/// Percent-encodes a path segment or query value.
pub(crate) fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
