//! UnifyTerm's Kafka plugin: topics with their backlog, consumer groups and their lag, the last
//! messages, read only. The window is `ut-queuewin`'s, built with Kafka's client only.

use ut_queuewin::{Engine, Product};

static PRODUCT: Product = Product {
    name: "kafka",
    title: ("Kafka", "Kafka"),
    icon: "KF",
    version: env!("CARGO_PKG_VERSION"),
    engines: &[Engine::Kafka],
    moved: false,
};

fn main() {
    ut_queuewin::run(&PRODUCT);
}
