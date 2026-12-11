//! UnifyTerm's message queues plugin, its last release: Kafka, RabbitMQ and RocketMQ in one
//! window, as before; its status line says to install kafka, rabbitmq or rocketmq instead. The
//! window is `ut-queuewin`'s.

use ut_queuewin::{Engine, Product};

static PRODUCT: Product = Product {
    name: "queues",
    title: ("Message queues", "消息队列"),
    icon: "MQ",
    version: env!("CARGO_PKG_VERSION"),
    engines: &[Engine::Kafka, Engine::Rabbitmq, Engine::Rocketmq],
    moved: true,
};

fn main() {
    ut_queuewin::run(&PRODUCT);
}
