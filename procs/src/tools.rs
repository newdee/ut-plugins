//! The tool agents get through `ut mcp` (as `procs_top`). It only reads, and gives no command
//! lines: they may hold passwords and keys.

use serde_json::{Value, json};
use ut_plugin_kit::text::one_line;

use crate::{Plugin, size};

const TOP_DEFAULT: u64 = 10;
const TOP_MOST: u64 = 50;

pub fn offered() -> Value {
    json!([
        {"name": "top", "readOnly": true,
         "title": "List the machine's busiest processes: pid, name, CPU (of the whole machine and of one core), memory and user",
         "inputSchema": {"type": "object", "properties": {
             "by": {"type": "string", "enum": ["cpu", "memory"], "description": "What to order by (cpu when absent)."},
             "limit": {"type": "integer", "minimum": 1, "maximum": TOP_MOST, "description": "How many (10 when absent)."}
         }}}
    ])
}

pub fn call(plugin: &Plugin, params: &Value) -> Value {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
    let result = match name {
        "top" => top(plugin, &arguments),
        other => Err(anyhow::anyhow!("no tool {other:?}")),
    };
    match result {
        Ok(text) => json!({"content": [{"type": "text", "text": text}], "isError": false}),
        Err(error) => {
            json!({"content": [{"type": "text", "text": format!("{error:#}")}], "isError": true})
        }
    }
}

fn top(plugin: &Plugin, arguments: &Value) -> anyhow::Result<String> {
    let by = arguments.get("by").and_then(Value::as_str).unwrap_or("cpu");
    if !matches!(by, "cpu" | "memory") {
        anyhow::bail!("by {by:?}: cpu or memory");
    }
    let limit = usize::try_from(
        arguments
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(TOP_DEFAULT)
            .clamp(1, TOP_MOST),
    )
    .unwrap_or(10);
    let sample = plugin.sample()?;
    let mut procs = sample.procs.clone();
    if by == "memory" {
        procs.sort_by(|a, b| b.memory.cmp(&a.memory).then_with(|| a.pid.cmp(&b.pid)));
    }
    let lines: Vec<String> = procs
        .iter()
        .take(limit)
        .map(|proc| {
            format!(
                "{}  {}  cpu {:.1}% ({:.1}% of one core)  mem {}  {}",
                proc.pid,
                one_line(&proc.name),
                Plugin::share(proc, sample.cores) * 100.0,
                proc.cpu_percent,
                size(proc.memory),
                one_line(&proc.user)
            )
        })
        .collect();
    Ok(lines.join("\n"))
}
