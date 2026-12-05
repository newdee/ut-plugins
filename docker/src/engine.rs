//! The docker command, and what its answers are read as. Containers come from `docker ps -aq`
//! and `docker inspect`; their CPU and memory from `docker stats` left running; their output from
//! `docker logs`. It follows the docker command's own context (`DOCKER_HOST`, `docker context`).

use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use chrono::DateTime;
use serde_json::Value;
use ut_plugin_kit::command::{Following, Program};
use ut_plugin_kit::text::{one_line, shortened};

/// The most of an error kept for the status line.
const ERROR_MOST: usize = 200;
/// The lines of a container's output given when its log is opened afresh.
pub const FIRST_LINES: u32 = 1000;
/// What a shell in a container runs: bash when it has one, else sh.
const SHELL: &str = "command -v bash >/dev/null 2>&1 && exec bash || exec sh";

/// The docker command to run.
#[derive(Debug, Clone)]
pub struct Docker {
    pub program: Program,
}

/// A container, as the plugin keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    /// Docker's state: `running`, `exited`, `restarting`, `paused`, `created`, `dead`.
    pub state: String,
    /// Its health check's word (`healthy`, `unhealthy`, `starting`), when it has one.
    pub health: Option<String>,
    pub exit_code: i64,
    /// When it last started, in milliseconds (0: never).
    pub started: i64,
    /// When it last ended, in milliseconds (0: never).
    #[serde(default)]
    pub finished: i64,
    /// Its last end was the kernel's, out of memory.
    #[serde(default)]
    pub oom: bool,
    pub project: Option<String>,
    pub ports: Vec<String>,
    pub command: String,
    pub restart: String,
    pub mounts: Vec<String>,
    pub networks: Vec<String>,
    /// The names of its environment's variables; their values are not kept.
    pub env_names: Vec<String>,
}

impl Container {
    pub fn running(&self) -> bool {
        self.state == "running"
    }

    /// The first 12 characters of its id, as `docker stats` names it.
    pub fn short_id(&self) -> &str {
        self.id.get(..12).unwrap_or(&self.id)
    }
}

/// What `docker stats` said of a running container.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Usage {
    /// As docker says it: of one core (150 is one and a half).
    pub cpu_percent: f64,
    pub memory: u64,
}

fn millis(value: Option<&Value>) -> i64 {
    value
        .and_then(Value::as_str)
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map_or(0, |time| time.timestamp_millis())
        .max(0)
}

fn text(value: &Value, pointer: &str) -> String {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// The containers in `docker inspect`'s answer, running first, then by name.
pub fn containers(data: &Value) -> Vec<Container> {
    let mut found: Vec<Container> = data
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row.get("Id")?.as_str()?.to_owned();
            let ports = ports_of(row);
            let args: Vec<String> = row
                .get("Args")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            let mut command = text(row, "/Path");
            for arg in &args {
                command.push(' ');
                command.push_str(arg);
            }
            Some(Container {
                name: text(row, "/Name").trim_start_matches('/').to_owned(),
                image: text(row, "/Config/Image"),
                state: text(row, "/State/Status"),
                health: row
                    .pointer("/State/Health/Status")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                exit_code: row
                    .pointer("/State/ExitCode")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
                started: millis(row.pointer("/State/StartedAt")),
                finished: millis(row.pointer("/State/FinishedAt")),
                oom: row
                    .pointer("/State/OOMKilled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                // On one line, as its filter and its row show it; a blank one is none.
                project: row
                    .pointer("/Config/Labels/com.docker.compose.project")
                    .and_then(Value::as_str)
                    .map(|project| one_line(project).trim().to_owned())
                    .filter(|project| !project.is_empty()),
                ports,
                command,
                restart: text(row, "/HostConfig/RestartPolicy/Name"),
                mounts: row
                    .get("Mounts")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|mount| {
                        let source = text(mount, "/Source");
                        let name = text(mount, "/Name");
                        let from = if source.is_empty() { name } else { source };
                        format!("{from} → {}", text(mount, "/Destination"))
                    })
                    .collect(),
                networks: row
                    .pointer("/NetworkSettings/Networks")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                    .map(|(name, network)| {
                        let ip = text(network, "/IPAddress");
                        if ip.is_empty() {
                            name.clone()
                        } else {
                            format!("{name} {ip}")
                        }
                    })
                    .collect(),
                env_names: row
                    .pointer("/Config/Env")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|pair| pair.split('=').next().unwrap_or_default().to_owned())
                    .filter(|name| !name.is_empty())
                    .collect(),
                id,
            })
        })
        .collect();
    found.sort_by(|a, b| {
        b.running()
            .cmp(&a.running())
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    found
}

/// A container's ports as `host-ip:host-port→inside`, or `inside` when it is not published.
fn ports_of(row: &Value) -> Vec<String> {
    let mut ports: Vec<String> = row
        .pointer("/NetworkSettings/Ports")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .flat_map(|(inside, outside)| {
            let bound: Vec<String> = outside
                .as_array()
                .into_iter()
                .flatten()
                .map(|bind| {
                    format!(
                        "{}:{}→{inside}",
                        text(bind, "/HostIp"),
                        text(bind, "/HostPort")
                    )
                })
                .collect();
            if bound.is_empty() {
                vec![inside.clone()]
            } else {
                bound
            }
        })
        .collect();
    ports.sort();
    ports.dedup();
    ports
}

/// A size as docker writes it (`412MiB`, `1.2GiB`, `18.5kB`, `0B`), in bytes.
pub fn bytes(text: &str) -> Option<u64> {
    let text = text.trim();
    let at = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(at);
    let number: f64 = number.parse().ok()?;
    let times: f64 = match unit.trim() {
        "B" | "" => 1.0,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    let bytes = (number * times).round();
    // A size is never below nothing, and never more than u64 holds.
    (0.0..1.8e19).contains(&bytes).then(|| {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let whole = bytes as u64;
        whole
    })
}

/// A line of `docker stats --format "{{json .}}"`: whose (the short id) and its usage. Docker
/// writes the terminal's codes around the JSON on the same line, as on a screen: before it, a
/// round's clearing (`ESC[2J ESC[H`, or `ESC[J ESC[H`); after it, the line's (`ESC[K`, Docker 27).
/// The first JSON value on the line is read; what comes before and after it is passed over.
pub fn usage_line(line: &str) -> Option<(String, Usage)> {
    let json: Value = serde_json::Deserializer::from_str(&line[line.find('{')?..])
        .into_iter::<Value>()
        .next()?
        .ok()?;
    let id = json.get("ID").and_then(Value::as_str)?;
    let cpu_percent = json
        .get("CPUPerc")
        .and_then(Value::as_str)?
        .trim()
        .trim_end_matches('%')
        .parse::<f64>()
        .ok()
        // Rust reads `"NaN`" and `"inf`" as numbers: they are no reading.
        .filter(|percent| percent.is_finite())?;
    let memory = json
        .get("MemUsage")
        .and_then(Value::as_str)?
        .split('/')
        .next()
        .and_then(bytes)?;
    Some((
        id.get(..12).unwrap_or(id).to_owned(),
        Usage {
            cpu_percent,
            memory,
        },
    ))
}

/// A line of `docker logs --timestamps`: its time in milliseconds and its words.
pub fn log_line(line: &str) -> (Option<i64>, &str) {
    match line.split_once(' ') {
        Some((stamp, rest)) => match DateTime::parse_from_rfc3339(stamp) {
            Ok(time) => (Some(time.timestamp_millis()), rest),
            Err(_) => (None, line),
        },
        None => (
            DateTime::parse_from_rfc3339(line)
                .ok()
                .map(|t| t.timestamp_millis()),
            "",
        ),
    }
}

/// The level a line says it is of, from a word near its start (`ERROR`, `warn:`, `level=info`,
/// `"level":"debug"`); none when it says none.
pub fn level_of(text: &str) -> Option<&'static str> {
    let head: String = text
        .chars()
        .take(80)
        .collect::<String>()
        .to_ascii_lowercase();
    let words = head
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty());
    for word in words {
        let level = match word {
            "error" | "err" | "fatal" | "panic" | "critical" | "crit" | "emerg" | "alert" => {
                "error"
            }
            "warn" | "warning" => "warn",
            "info" | "notice" => "info",
            "debug" => "debug",
            "trace" => "trace",
            _ => continue,
        };
        return Some(level);
    }
    None
}

impl Docker {
    fn args_text(args: &[&str]) -> String {
        args.iter().take(2).copied().collect::<Vec<_>>().join(" ")
    }

    /// Runs docker; what it printed, or why it failed.
    pub fn text(&self, args: &[&str], within: Duration) -> Result<String> {
        let output = self.program.run(args, None, &[], within)?;
        if output.succeeded {
            return Ok(output.out);
        }
        let said = if output.err.trim().is_empty() {
            &output.out
        } else {
            &output.err
        };
        bail!(
            "docker {} failed: {}",
            Self::args_text(args),
            shortened(said, ERROR_MOST)
        )
    }

    /// The daemon's version and how many cores it has.
    pub fn about(&self, within: Duration) -> Result<(String, u32)> {
        let said = self.text(
            &["info", "--format", "{{.ServerVersion}} {{.NCPU}}"],
            within,
        )?;
        let mut words = said.split_whitespace();
        let version = words.next().context("docker info said nothing")?.to_owned();
        let cores = words
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(1)
            .max(1);
        Ok((version, cores))
    }

    /// Every container, running or not.
    pub fn containers(&self, within: Duration) -> Result<Vec<Container>> {
        let until = std::time::Instant::now() + within;
        let ids = self.text(&["ps", "-aq", "--no-trunc"], within)?;
        let ids: Vec<&str> = ids.split_whitespace().collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut args = vec!["inspect"];
        args.extend(ids.iter().copied());
        let left = until.saturating_duration_since(std::time::Instant::now());
        let out = match self.text(&args, left) {
            Ok(out) => out,
            // One removed between the two calls: inspect says so, and gives the others.
            Err(error) if format!("{error:#}").contains("No such") => {
                let output = self.program.run(&args, None, &[], left)?;
                output.out
            }
            Err(error) => return Err(error),
        };
        let data: Value = serde_json::from_str(out.trim()).with_context(|| {
            format!(
                "docker inspect printed no JSON: {}",
                shortened(&out, ERROR_MOST)
            )
        })?;
        Ok(containers(&data))
    }

    /// `docker restart`, `stop` or `start` of one container.
    pub fn act(&self, verb: &str, id: &str, within: Duration) -> Result<()> {
        if !matches!(verb, "restart" | "stop" | "start") {
            bail!("no such action: {verb}");
        }
        self.text(&[verb, id], within).map(drop)
    }

    /// The CPU and memory of every running container, said again each second until stopped.
    pub fn stats(&self) -> Result<Following> {
        self.program
            .follow(&["stats", "--format", "{{json .}}"], &[])
    }

    /// The engine's events from `since` (`docker events --since`: seconds, with nanoseconds after
    /// a point; `0`: every one it still keeps), then each as it comes, until stopped.
    pub fn events(&self, since: &str) -> Result<Following> {
        self.program
            .follow(&["events", "--since", since, "--format", "{{json .}}"], &[])
    }

    /// A container's output, followed: from `since` (milliseconds), else its last
    /// [`FIRST_LINES`] lines.
    pub fn follow_logs(&self, id: &str, since: Option<i64>) -> Result<Following> {
        let from = since
            .map(|millis| format!("{}.{:03}", millis.div_euclid(1000), millis.rem_euclid(1000)));
        let tail = FIRST_LINES.to_string();
        let mut args = vec!["logs", "-f", "--timestamps"];
        match &from {
            Some(from) => args.extend(["--since", from.as_str()]),
            None => args.extend(["--tail", tail.as_str()]),
        }
        args.push(id);
        self.program.follow(&args, &[])
    }

    /// A container's last `lines` lines of output (both streams, as docker gives them).
    pub fn tail(&self, id: &str, lines: u32, within: Duration) -> Result<Vec<String>> {
        let count = lines.to_string();
        let output = self.program.run(
            &["logs", "--timestamps", "--tail", &count, id],
            None,
            &[],
            within,
        )?;
        if !output.succeeded {
            bail!("docker logs failed: {}", shortened(&output.err, ERROR_MOST));
        }
        let mut all: Vec<String> = output
            .out
            .lines()
            .chain(output.err.lines())
            .map(str::to_owned)
            .collect();
        // Both streams together, in time order (each line begins with its time).
        all.sort();
        Ok(all)
    }

    /// The command that opens a shell in a container, for a tab of its own.
    pub fn shell_command(&self, id: &str) -> Vec<String> {
        let mut command = vec![self.program.program.to_string_lossy().into_owned()];
        command.extend(self.program.before.iter().cloned());
        command.extend(["exec", "-it", id, "sh", "-c", SHELL].map(str::to_owned));
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inspect_is_read_with_its_ports_mounts_and_only_its_variables_names() {
        let data = json!([
            {"Id": "b".repeat(64), "Name": "/web", "Created": "2026-11-30T01:00:00Z",
             "Path": "nginx", "Args": ["-g", "daemon off;"],
             "State": {"Status": "exited", "ExitCode": 137, "StartedAt": "2026-11-30T01:00:01Z"},
             "Config": {"Image": "nginx:1", "Env": ["PATH=/bin", "SECRET=hunter2"], "Labels": {}},
             "HostConfig": {"RestartPolicy": {"Name": "no"}}, "Mounts": [], "NetworkSettings": {"Ports": {}, "Networks": {}}},
            {"Id": "a".repeat(64), "Name": "/shop-api-1", "Created": "2026-11-30T00:00:00Z",
             "Path": "node", "Args": ["server.js"],
             "State": {"Status": "running", "ExitCode": 0, "StartedAt": "2026-12-01T06:41:02.5Z",
                       "Health": {"Status": "unhealthy"}},
             "Config": {"Image": "shop/api:2.4", "Env": ["NODE_ENV=production", "JWT_SECRET=s3cr3t"],
                        "Labels": {"com.docker.compose.project": "shop"}},
             "HostConfig": {"RestartPolicy": {"Name": "unless-stopped"}},
             "Mounts": [{"Type": "bind", "Source": "/srv/data", "Destination": "/app/data"},
                        {"Type": "volume", "Name": "cache", "Source": "", "Destination": "/cache"}],
             "NetworkSettings": {"Ports": {"8080/tcp": [{"HostIp": "0.0.0.0", "HostPort": "8080"}], "9229/tcp": null},
                                 "Networks": {"shop_default": {"IPAddress": "172.18.0.2"}}}},
            {"Name": "no id"},
            {"Id": "c".repeat(64), "Name": "/blank", "State": {"Status": "running"},
             "Config": {"Labels": {"com.docker.compose.project": "  "}}},
            {"Id": "e".repeat(64), "Name": "/odd", "State": {"Status": "running"},
             "Config": {"Labels": {"com.docker.compose.project": " two\nlines "}}}
        ]);
        let found = containers(&data);
        let projects: Vec<(&str, Option<&str>)> = found
            .iter()
            .map(|container| (container.name.as_str(), container.project.as_deref()))
            .collect();
        assert_eq!(
            projects,
            [
                ("blank", None),
                ("odd", Some("two lines")),
                ("shop-api-1", Some("shop")),
                ("web", None)
            ],
            "a blank project is none; one on many lines on one"
        );
        let found: Vec<Container> = found
            .into_iter()
            .filter(|container| container.name != "blank" && container.name != "odd")
            .collect();
        assert_eq!(found.len(), 2);
        let api = &found[0];
        assert_eq!(api.name, "shop-api-1", "running first");
        assert_eq!(api.health.as_deref(), Some("unhealthy"));
        assert_eq!(api.started, 1_796_107_262_500);
        assert_eq!(api.project.as_deref(), Some("shop"));
        assert_eq!(api.ports, ["0.0.0.0:8080→8080/tcp", "9229/tcp"]);
        assert_eq!(api.mounts, ["/srv/data → /app/data", "cache → /cache"]);
        assert_eq!(api.networks, ["shop_default 172.18.0.2"]);
        assert_eq!(api.command, "node server.js");
        assert_eq!(api.env_names, ["NODE_ENV", "JWT_SECRET"]);
        let kept = serde_json::to_string(&found).expect("json");
        assert!(
            !kept.contains("s3cr3t") && !kept.contains("hunter2"),
            "no value kept: {kept}"
        );
        assert_eq!(found[1].exit_code, 137);
        assert_eq!(found[1].short_id(), "bbbbbbbbbbbb");
    }

    #[test]
    fn sizes_and_stats_lines_read() {
        assert_eq!(bytes("412MiB"), Some(412 * 1024 * 1024));
        assert_eq!(bytes("1.5GiB"), Some(1_610_612_736));
        assert_eq!(bytes("18.5kB"), Some(18_500));
        assert_eq!(bytes("0B"), Some(0));
        assert_eq!(bytes("lots"), None);
        let line = "\u{1b}[2J\u{1b}[H{\"ID\":\"3f9a2c71e0b4\",\"CPUPerc\":\"152.50%\",\"MemUsage\":\"412MiB / 7.6GiB\"}";
        let (id, usage) = usage_line(line).expect("read");
        assert_eq!(id, "3f9a2c71e0b4");
        assert!((usage.cpu_percent - 152.5).abs() < 1e-9);
        assert_eq!(usage.memory, 412 * 1024 * 1024);
        assert_eq!(usage_line("--"), None);
        // As Docker 27 writes it: a round's clearing before, the line's after.
        let line = "\u{1b}[J\u{1b}[H{\"ID\":\"3f9a2c71e0b4\",\"CPUPerc\":\"0.50%\",\"MemUsage\":\"512KiB / 31.22GiB\"}\u{1b}[K";
        let (id, usage) = usage_line(line).expect("read, the codes after it passed over");
        assert_eq!((id.as_str(), usage.memory), ("3f9a2c71e0b4", 512 * 1024));
        assert_eq!(usage_line("\u{1b}[K"), None, "a round's last line");
        for odd in ["NaN%", "inf%", "-inf%", "--"] {
            let line = format!(
                "{{\"ID\":\"3f9a2c71e0b4\",\"CPUPerc\":\"{odd}\",\"MemUsage\":\"1MiB / 2GiB\"}}"
            );
            assert_eq!(usage_line(&line), None, "{odd}: no reading");
        }
    }

    #[test]
    fn a_log_line_gives_its_time_and_level() {
        let (time, words) = log_line("2026-12-01T01:41:30.123456789Z ERROR connect ECONNREFUSED");
        assert_eq!(time, Some(1_796_089_290_123));
        assert_eq!(words, "ERROR connect ECONNREFUSED");
        assert_eq!(log_line("no time here"), (None, "no time here"));
        assert_eq!(level_of("ERROR connect"), Some("error"));
        assert_eq!(level_of("2026-12-01 [warn] slow"), Some("warn"));
        assert_eq!(
            level_of("{\"level\":\"debug\",\"msg\":\"x\"}"),
            Some("debug")
        );
        assert_eq!(level_of("level=info msg=ok"), Some("info"));
        assert_eq!(level_of("GET /api 200"), None);
        assert_eq!(level_of("terrorist"), None, "a whole word only");
    }

    #[test]
    fn a_shell_runs_bash_when_there_is_one() {
        let docker = Docker {
            program: Program {
                program: "docker".into(),
                before: vec!["--context".into(), "remote".into()],
            },
        };
        let command = docker.shell_command("abc");
        assert_eq!(
            &command[..6],
            ["docker", "--context", "remote", "exec", "-it", "abc"]
        );
        assert_eq!(command.last().map(String::as_str), Some(SHELL));
    }
}
