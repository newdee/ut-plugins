//! UnifyTerm's RocketMQ plugin: topics with their backlog, consumer groups and their lag, the
//! last messages, read only. The window is `ut-queuewin`'s, built with RocketMQ's client only.

use ut_queuewin::{Engine, Product};

static PRODUCT: Product = Product {
    name: "rocketmq",
    title: ("RocketMQ", "RocketMQ"),
    icon: "RM",
    version: env!("CARGO_PKG_VERSION"),
    engines: &[Engine::Rocketmq],
    moved: false,
};

fn main() {
    ut_queuewin::run(&PRODUCT);
}
