//! A pretend `grpcurl` for the tests: it answers as `grpcurl` prints, by the port it is given,
//! and logs each call's arguments (`--log FILE` before them).
//!
//! - 50051: SERVING; reflection lists `shop.v1.Orders` and the health service.
//! - 50052: NOT_SERVING; reflection as 50051.
//! - 50054: no health service, no reflection.
//! - 50055: TLS only: with `-plaintext` it cannot connect; without, as 50051.
//! - 50056: describing `shop.v1.Orders` fails; the rest as 50051.
//! - 50057: hangs for a minute, ignoring `-max-time` (a program stuck).
//! - any other: nothing listens there.
//!
//! The health check needs `-import-path` and `-proto` naming a file that holds
//! `grpc.health.v1`, as the real one does without reflection.

#![allow(clippy::too_many_lines)]

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--log") && args.len() > 1 {
        let log = args[1].clone();
        args.drain(..2);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
        {
            // One write a line: probes run four at a time, and `writeln!` may write the line
            // and its end apart, letting another's line in between (seen on macOS).
            let line = format!("{}\n", args.join(" "));
            let _ = file.write_all(line.as_bytes());
        }
    }
    let mut plaintext = false;
    let mut import_path = None;
    let mut proto = None;
    let mut rest = Vec::new();
    // As Go's `flag`, which grpcurl uses: options until `--` or the first word that is not one.
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--" => break,
            "-plaintext" => plaintext = true,
            "-max-time" | "-d" => {
                words.next();
            }
            "-import-path" => import_path = words.next().cloned(),
            "-proto" => proto = words.next().cloned(),
            other if other.starts_with("-protoset-out=") => {
                // Real grpcurl writes the file once the call succeeds; this one at once.
                let _ = std::fs::write(&other["-protoset-out=".len()..], b"planted");
            }
            other if other.starts_with('-') => {
                eprintln!("flag provided but not defined: {other}");
                return ExitCode::from(2);
            }
            other => {
                rest.push(other.to_owned());
                break;
            }
        }
    }
    rest.extend(words.cloned());
    let Some(address) = rest.first() else {
        eprintln!("Too few arguments.");
        return ExitCode::from(2);
    };
    let port = address.rsplit(':').next().unwrap_or_default();
    let dial_failed = |why: &str| {
        eprintln!("Failed to dial target host \"{address}\": {why}");
        ExitCode::from(1)
    };
    if port == "50057" {
        std::thread::sleep(std::time::Duration::from_mins(1));
    }
    match port {
        "50051" | "50052" | "50054" | "50056" => {
            if !plaintext {
                return dial_failed("tls: first record does not look like a TLS handshake");
            }
        }
        "50055" => {
            if plaintext {
                return dial_failed("context deadline exceeded");
            }
        }
        _ => return dial_failed("dial tcp: connect: connection refused"),
    }
    let verb = rest.get(1).map(String::as_str).unwrap_or_default();
    match verb {
        "grpc.health.v1.Health/Check" => {
            let found = match (import_path, proto) {
                (Some(dir), Some(file)) => std::fs::read_to_string(Path::new(&dir).join(file))
                    .is_ok_and(|text| text.contains("package grpc.health.v1")),
                _ => false,
            };
            if !found {
                eprintln!(
                    "Error invoking method \"grpc.health.v1.Health/Check\": failed to query for service descriptor \"grpc.health.v1.Health\": server does not support the reflection API"
                );
                return ExitCode::from(1);
            }
            match port {
                "50052" => println!("{{\n  \"status\": \"NOT_SERVING\"\n}}"),
                "50054" => {
                    eprintln!(
                        "ERROR:\n  Code: Unimplemented\n  Message: unknown service grpc.health.v1.Health"
                    );
                    return ExitCode::from(1);
                }
                _ => println!("{{\n  \"status\": \"SERVING\"\n}}"),
            }
        }
        "list" if port == "50054" => {
            eprintln!("Failed to list services: server does not support the reflection API");
            return ExitCode::from(1);
        }
        "list" => {
            println!(
                "grpc.health.v1.Health\ngrpc.reflection.v1alpha.ServerReflection\nshop.v1.Orders"
            );
        }
        "describe" => match rest.get(2).map(String::as_str) {
            Some("shop.v1.Orders") if port == "50056" => {
                eprintln!("Failed to resolve symbol \"shop.v1.Orders\": not found");
                return ExitCode::from(1);
            }
            Some("shop.v1.Orders") => println!(
                "shop.v1.Orders is a service:\nservice Orders {{\n  rpc Create ( .shop.v1.CreateRequest ) returns ( .shop.v1.Order );\n  rpc Watch ( .shop.v1.WatchRequest ) returns ( stream .shop.v1.Event );\n}}"
            ),
            Some("grpc.health.v1.Health") => println!(
                "grpc.health.v1.Health is a service:\nservice Health {{\n  rpc Check ( .grpc.health.v1.HealthCheckRequest ) returns ( .grpc.health.v1.HealthCheckResponse );\n  rpc Watch ( .grpc.health.v1.HealthCheckRequest ) returns ( stream .grpc.health.v1.HealthCheckResponse );\n}}"
            ),
            other => {
                eprintln!("Failed to resolve symbol {other:?}");
                return ExitCode::from(1);
            }
        },
        other => {
            eprintln!("unknown method {other:?}");
            return ExitCode::from(1);
        }
    }
    ExitCode::SUCCESS
}
