//! A plugin for the kit's tests. `rows/list`, `log/open` and `action/run` take as long as
//! `params.sleep_ms` says, or, once, what the action before set (`params.sleep_next_ms`), so the
//! same request can be slow the second time. `rows/list` answers how many lists were asked for so
//! far, and panics when `params.panic` is given; `log/open` answers how many were opened.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use ut_plugin_kit::rpc::{self, Refusal};

#[derive(Default)]
struct Slow {
    lists: AtomicU64,
    opened: AtomicU64,
    /// How long the next `rows/list` or `log/open` takes, once.
    next_ms: AtomicU64,
}

impl Slow {
    fn sleep_for(&self, params: &Value) {
        let asked = params.get("sleep_ms").and_then(Value::as_u64).unwrap_or(0);
        let next = self.next_ms.swap(0, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(asked.max(next)));
    }
}

impl rpc::Plugin for Slow {
    fn manifest(&self) -> Value {
        json!({"protocol": rpc::PROTOCOL, "name": "slow", "title": "Slow", "version": "0.0.0",
               "views": [{"id": "things", "kind": "table", "title": "Things",
                          "columns": [{"id": "name", "title": "Name", "kind": "text"}]}]})
    }

    fn answer(&self, method: &str, params: &Value) -> Result<Value, Refusal> {
        match method {
            "rows/list" => {
                assert!(params.get("panic").is_none(), "asked to panic");
                self.sleep_for(params);
                let lists = self.lists.fetch_add(1, Ordering::SeqCst) + 1;
                Ok(json!({"rows": [], "lists": lists}))
            }
            "log/open" => {
                self.sleep_for(params);
                let opened = self.opened.fetch_add(1, Ordering::SeqCst) + 1;
                Ok(json!({"stream": opened.to_string()}))
            }
            "action/run" => {
                let asked = params.get("sleep_ms").and_then(Value::as_u64).unwrap_or(0);
                std::thread::sleep(Duration::from_millis(asked));
                if let Some(next) = params.get("sleep_next_ms").and_then(Value::as_u64) {
                    self.next_ms.store(next, Ordering::SeqCst);
                }
                Ok(json!({"note": "done"}))
            }
            other => Err(Refusal::no_method(other)),
        }
    }

    fn knows_web(&self) -> bool {
        true
    }
}

fn main() {
    rpc::serve("slow", |_, _| Slow::default());
}
