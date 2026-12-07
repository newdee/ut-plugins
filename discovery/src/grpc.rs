//! A gRPC instance probed through `grpcurl`: its health (gRPC's health service, with the plugin's
//! own copy of its proto, so a server without reflection is asked all the same), then its services
//! and their methods by reflection. Nothing is called but those.
//!
//! The design: `docs/design-discovery.md`, section 6.

use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use ut_plugin_kit::command::Program;

/// gRPC's health service, as `grpc.health.v1` defines it: given to `grpcurl` with `-proto`.
pub const HEALTH_PROTO: &str = r#"syntax = "proto3";
package grpc.health.v1;
message HealthCheckRequest { string service = 1; }
message HealthCheckResponse {
  enum ServingStatus { UNKNOWN = 0; SERVING = 1; NOT_SERVING = 2; SERVICE_UNKNOWN = 3; }
  ServingStatus status = 1;
}
service Health {
  rpc Check(HealthCheckRequest) returns (HealthCheckResponse);
  rpc Watch(HealthCheckRequest) returns (stream HealthCheckResponse);
}
"#;
/// The file name of [`HEALTH_PROTO`].
pub const HEALTH_FILE: &str = "health.proto";
/// The most services described of one instance.
pub const SERVICES_MOST: usize = 20;
/// The most methods kept of one service.
const METHODS_MOST: usize = 200;
/// What a reason is cut to.
const REASON_MOST: usize = 300;
/// What a name is cut to.
const NAME_MOST: usize = 200;
/// Time over `-max-time` for `grpcurl` itself to start and end.
const START_MARGIN: Duration = Duration::from_secs(3);
/// The reflection services every reflecting server lists: not the instance's own.
const REFLECTION: [&str; 2] = [
    "grpc.reflection.v1alpha.ServerReflection",
    "grpc.reflection.v1.ServerReflection",
];

/// What the health service said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Health {
    Serving,
    NotServing,
    /// `UNKNOWN`, or `SERVICE_UNKNOWN`.
    Unknown,
    /// The server serves gRPC but not the health service.
    #[expect(
        clippy::enum_variant_names,
        reason = "the health service, not this enum"
    )]
    NoHealth,
    /// It could not be asked: why, as `grpcurl` said it.
    Failed {
        reason: String,
    },
}

impl Health {
    /// Whether the instance answered as a gRPC server.
    pub fn answered(&self) -> bool {
        !matches!(self, Self::Failed { .. })
    }
}

/// One method of a service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Method {
    pub name: String,
    pub input: String,
    pub output: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub client_stream: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub server_stream: bool,
}

impl Method {
    /// As a proto file writes it.
    pub fn shown(&self) -> String {
        let stream = |on: bool| if on { "stream " } else { "" };
        format!(
            "rpc {}({}{}) returns ({}{})",
            self.name,
            stream(self.client_stream),
            self.input,
            stream(self.server_stream),
            self.output
        )
    }
}

/// A service the instance serves, with its methods.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Served {
    pub name: String,
    pub methods: Vec<Method>,
}

/// What reflection said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Methods {
    Listed {
        services: Vec<Served>,
        /// More services than [`SERVICES_MOST`], or out of time: the first are kept.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cut: bool,
    },
    /// The server does not serve reflection.
    NoReflection,
    /// It could not be asked: why.
    Failed { reason: String },
    /// Not asked: the instance could not be reached at all.
    NotAsked,
}

/// A probe of one instance: when, where, how, and what it found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probe {
    pub at: i64,
    pub address: String,
    pub tls: bool,
    pub health: Health,
    pub methods: Methods,
}

/// How a probe runs: the program, the folder of [`HEALTH_FILE`], each step's time.
#[derive(Debug, Clone, Copy)]
pub struct Prober<'a> {
    pub program: &'a Program,
    pub protos: &'a Path,
    pub step: Duration,
    /// When the whole probe must be done (describing stops there).
    pub until: Instant,
}

impl Prober<'_> {
    /// Probes `address` (plain, or TLS with certificates checked), at `now`. Err: `grpcurl`
    /// itself could not be started (why): nothing is known of the instance.
    pub fn probe(&self, address: &str, tls: bool, now: i64) -> Result<Probe, String> {
        let health = self.health(address, tls)?;
        let methods = match &health {
            Health::Failed { reason } if unreachable(reason) => Methods::NotAsked,
            _ => self.methods(address, tls),
        };
        Ok(Probe {
            at: now,
            address: address.to_owned(),
            tls,
            health,
            methods,
        })
    }

    /// `grpcurl`'s arguments: plain or not, the time, a step's own options, then `--` and the
    /// rest. The rest (an instance's address, a service's name) were written by others: after
    /// `--` none of them is ever read as an option (an address `-protoset-out=FILE` would have
    /// `grpcurl` write that file).
    fn args(&self, tls: bool, options: &[&str], rest: &[&str]) -> Vec<String> {
        let step = self.step.as_secs().max(1).to_string();
        let mut args: Vec<&str> = Vec::new();
        if !tls {
            args.push("-plaintext");
        }
        args.extend(["-max-time", &step]);
        args.extend(options);
        args.push("--");
        args.extend(rest);
        args.into_iter().map(str::to_owned).collect()
    }

    fn run(&self, args: &[String]) -> Result<(String, String, bool), String> {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.program
            .run(&args, None, &[], self.step + START_MARGIN)
            .map(|output| (output.out, output.err, output.succeeded))
            .map_err(|error| format!("{error:#}"))
    }

    fn health(&self, address: &str, tls: bool) -> Result<Health, String> {
        let protos = self.protos.to_string_lossy();
        let args = self.args(
            tls,
            &["-import-path", &protos, "-proto", HEALTH_FILE, "-d", "{}"],
            &[address, "grpc.health.v1.Health/Check"],
        );
        Ok(match self.run(&args) {
            // `Program::run`'s words when the program did not start.
            Err(reason) if reason.starts_with("starting ") => return Err(reason_of(&reason)),
            Err(reason) => Health::Failed {
                reason: reason_of(&reason),
            },
            Ok((out, _, true)) => health_of(&out),
            Ok((_, err, false)) if err.contains("Unimplemented") => Health::NoHealth,
            Ok((out, err, false)) => Health::Failed {
                reason: reason_of(if err.trim().is_empty() { &out } else { &err }),
            },
        })
    }

    fn methods(&self, address: &str, tls: bool) -> Methods {
        let args = self.args(tls, &[], &[address, "list"]);
        let names = match self.run(&args) {
            Err(reason) => {
                return Methods::Failed {
                    reason: reason_of(&reason),
                };
            }
            Ok((out, _, true)) => listed(&out),
            Ok((out, err, false)) => {
                let said = if err.trim().is_empty() { out } else { err };
                if said.contains("reflection API") || said.contains("Unimplemented") {
                    return Methods::NoReflection;
                }
                return Methods::Failed {
                    reason: reason_of(&said),
                };
            }
        };
        let mut cut = names.len() > SERVICES_MOST;
        let mut services = Vec::new();
        for name in names.into_iter().take(SERVICES_MOST) {
            if Instant::now() >= self.until {
                cut = true;
                break;
            }
            let args = self.args(tls, &[], &[address, "describe", &name]);
            let methods = match self.run(&args) {
                Ok((out, _, true)) => described(&out),
                // A service that does not describe is listed with no methods.
                _ => Vec::new(),
            };
            services.push(Served { name, methods });
        }
        Methods::Listed { services, cut }
    }
}

/// Whether a failure means the instance was not reached (nothing more is asked of it).
fn unreachable(reason: &str) -> bool {
    let lower = reason.to_ascii_lowercase();
    [
        "failed to dial",
        "connection refused",
        "deadline exceeded",
        "no such host",
        "took more than",
    ]
    .iter()
    .any(|sign| lower.contains(sign))
}

/// Text from a server or a program: no control characters, on one line, its spaces run together,
/// shortened.
pub fn clean(text: &str, most: usize) -> String {
    let kept: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = ut_plugin_kit::text::one_line(&kept);
    ut_plugin_kit::text::shortened(&line.split_whitespace().collect::<Vec<_>>().join(" "), most)
}

fn reason_of(said: &str) -> String {
    // `grpcurl` writes `ERROR:` then `Code:` and `Message:` lines: kept as one line.
    clean(said.trim().trim_start_matches("ERROR:"), REASON_MOST)
}

/// The health service's answer: `{"status": "SERVING"}`; `{}` is UNKNOWN (zero is not printed).
fn health_of(out: &str) -> Health {
    let status = serde_json::from_str::<serde_json::Value>(out.trim())
        .ok()
        .and_then(|value| {
            value
                .get("status")
                .and_then(|status| status.as_str().map(str::to_owned))
        });
    match status.as_deref() {
        Some("SERVING") => Health::Serving,
        Some("NOT_SERVING") => Health::NotServing,
        _ => Health::Unknown,
    }
}

/// `grpcurl list`'s lines: the services, the reflection services left out.
fn listed(out: &str) -> Vec<String> {
    let mut names: Vec<String> = out
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !REFLECTION.contains(line))
        .map(|line| clean(line, NAME_MOST))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// `grpcurl describe SERVICE`'s `rpc` lines as methods.
fn described(out: &str) -> Vec<Method> {
    out.lines()
        .filter_map(|line| method_of(line.trim()))
        .take(METHODS_MOST)
        .collect()
}

/// One `rpc Name ( [stream] .pkg.In ) returns ( [stream] .pkg.Out );` line.
fn method_of(line: &str) -> Option<Method> {
    let rest = line.strip_prefix("rpc ")?;
    let (name, rest) = rest.split_once('(')?;
    let (input, rest) = rest.split_once(')')?;
    let rest = rest.trim_start().strip_prefix("returns")?;
    let (_, rest) = rest.split_once('(')?;
    let (output, _) = rest.split_once(')')?;
    let part = |text: &str| {
        let text = text.trim();
        match text.strip_prefix("stream ") {
            Some(type_name) => (
                true,
                clean(type_name.trim().trim_start_matches('.'), NAME_MOST),
            ),
            None => (false, clean(text.trim_start_matches('.'), NAME_MOST)),
        }
    };
    let (client_stream, input) = part(input);
    let (server_stream, output) = part(output);
    let name = clean(name.trim(), NAME_MOST);
    if name.is_empty() || input.is_empty() || output.is_empty() {
        return None;
    }
    Some(Method {
        name,
        input,
        output,
        client_stream,
        server_stream,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grpcurls_health_answers_are_read() {
        assert_eq!(
            health_of("{\n  \"status\": \"SERVING\"\n}\n"),
            Health::Serving
        );
        assert_eq!(
            health_of("{\"status\":\"NOT_SERVING\"}"),
            Health::NotServing
        );
        assert_eq!(health_of("{\n}\n"), Health::Unknown);
        assert_eq!(
            health_of("{\"status\":\"SERVICE_UNKNOWN\"}"),
            Health::Unknown
        );
        assert_eq!(
            reason_of("ERROR:\n  Code: Unavailable\n  Message: connection\x1b[31m closed\n"),
            "Code: Unavailable Message: connection [31m closed"
        );
    }

    #[test]
    fn a_service_list_leaves_reflection_out() {
        let out = "shop.v1.Orders\ngrpc.health.v1.Health\ngrpc.reflection.v1alpha.ServerReflection\n\nshop.v1.Orders\n";
        assert_eq!(listed(out), ["grpc.health.v1.Health", "shop.v1.Orders"]);
    }

    #[test]
    fn a_description_gives_its_methods_streams_and_all() {
        let out = "shop.v1.Orders is a service:\nservice Orders {\n  rpc Create ( .shop.v1.CreateRequest ) returns ( .shop.v1.Order );\n  rpc Watch ( .shop.v1.WatchRequest ) returns ( stream .shop.v1.Event );\n  rpc Upload ( stream .shop.v1.Chunk ) returns ( .google.protobuf.Empty ) {\n    option deprecated = true;\n  }\n  rpc Broken ( returns\n}\n";
        let methods = described(out);
        assert_eq!(methods.len(), 3);
        assert_eq!(
            methods[0].shown(),
            "rpc Create(shop.v1.CreateRequest) returns (shop.v1.Order)"
        );
        assert!(methods[1].server_stream && !methods[1].client_stream);
        assert_eq!(
            methods[2].shown(),
            "rpc Upload(stream shop.v1.Chunk) returns (google.protobuf.Empty)"
        );
    }

    #[test]
    fn a_failure_to_reach_asks_nothing_more() {
        assert!(unreachable(
            "Failed to dial target host \"10.0.0.1:9090\": connection refused"
        ));
        assert!(unreachable("grpcurl list took more than 8s"));
        assert!(!unreachable("Code: Unimplemented Message: unknown service"));
    }
}
