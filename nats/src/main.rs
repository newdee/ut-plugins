//! UnifyTerm's NATS plugin: JetStream streams with their backlog, consumers and their lag, the
//! last messages, read only. The window is `ut-queuewin`'s, built with NATS's own client only.

use ut_queuewin::{Engine, Product};

static PRODUCT: Product = Product {
    name: "nats",
    title: ("NATS", "NATS"),
    icon: "NT",
    version: env!("CARGO_PKG_VERSION"),
    engines: &[Engine::Nats],
    moved: false,
};

fn main() {
    ut_queuewin::run(&PRODUCT);
}
