//! The window UnifyTerm's log search plugins share (elasticsearch, loki): written once, so the two
//! read the same. A plugin gives its [`window::Engine`] (its client: targets, details, search,
//! the hits around one) and runs [`window::run`]. The design: `docs/design-logs.md`.

pub mod connection;
pub mod hit;
pub mod http;
pub mod searches;
pub mod window;
pub mod words;

pub use connection::{Connection, Kind, SEP};
pub use hit::{Hit, Level};
pub use http::{Http, Refused, encoded};
pub use window::{Ask, Details, Engine, EngineWords, Found, Read, Spec, Target, run};
