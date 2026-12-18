//! What this repository's plugin tests share.
//!
//! - [`taken_in`]: the keys the newest UnifyTerm takes first.
//! - [`web`]: a plugin started for the web page (`ut plugin serve`).
//! - [`process`]: whether a program a test started still runs (its id and its name).

use serde::Serialize;

pub mod process;
pub mod web;

/// The actions of `manifest` whose key the newest UnifyTerm takes first in a part of a view they
/// are in (so the action never runs by its key there), as UnifyTerm says them: `action start: s is
/// taken in view tunnels (table): sort`. `manifest` is any client's manifest: it is read again as
/// the newest UnifyTerm reads it.
#[must_use]
pub fn taken_in(manifest: &impl Serialize) -> Vec<String> {
    let value = serde_json::to_value(manifest).expect("a manifest is JSON");
    let manifest: unifyterm_plugin::manifest::Manifest =
        serde_json::from_value(value).expect("the newest UnifyTerm reads the manifest");
    unifyterm_plugin::keys::taken_in(&manifest)
        .iter()
        .map(ToString::to_string)
        .collect()
}
