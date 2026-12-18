//! What this repository's UnifyTerm plugins share.
//!
//! - [`kept`]: a saved file two runs of a plugin share, changed item by item under a lock.
//! - [`rpc`]: UnifyTerm's plugin protocol 1 (JSON-RPC 2.0, one message a line on standard input
//!   and output; `docs/plan-plugins.md` in UnifyTerm): the hello, the requests in order, the
//!   notices, and the plugin's own asks of UnifyTerm (`secret/*`, `host/open`). The keys
//!   UnifyTerm takes before an action's are its own list: `unifyterm_plugin::keys` (0.19), which
//!   each plugin's tests ask.
//! - [`address`]: whether a web address names this machine (never through a proxy).
//! - [`command`]: a program (gh) run with a time limit.
//! - [`http`] (feature `http`): a web address fetched with a time limit, through the proxy given.
//! - [`rules`]: the colors numbers take by their value (UnifyTerm 0.26), and a table's `trend`.
//! - [`series`]: a chart's points kept over time, what each chart was told, and a series'
//!   steady color.
//! - [`sources`]: the person's own entries (UnifyTerm 0.21's `sources` component): its requests
//!   read, its answers written.
//! - [`state`]: a JSON file the plugin keeps in its folder.
//! - [`text`]: what text from others is made into before it is shown or given to agents.

pub mod address;
pub mod command;
#[cfg(feature = "http")]
pub mod http;
pub mod kept;
pub mod rpc;
pub mod rules;
pub mod series;
pub mod sources;
pub mod state;
pub mod text;
