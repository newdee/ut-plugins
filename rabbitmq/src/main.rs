//! UnifyTerm's RabbitMQ plugin: queues with their backlog, their consumers, the next messages,
//! read through the management API. The window is `ut-queuewin`'s, built with RabbitMQ's client
//! only.

use ut_queuewin::{Engine, Product};

static PRODUCT: Product = Product {
    name: "rabbitmq",
    title: ("RabbitMQ", "RabbitMQ"),
    icon: "RQ",
    version: env!("CARGO_PKG_VERSION"),
    engines: &[Engine::Rabbitmq],
    moved: false,
};

fn main() {
    ut_queuewin::run(&PRODUCT);
}
