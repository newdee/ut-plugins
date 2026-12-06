//! A pretend gh for the tests and the demo: `fake_gh --fake-dir DIR <gh's arguments>`.
//!
//! DIR/world.json holds what GitHub would: `me`, `notifications` (rows as `GET /notifications`
//! gives them, each with `participating` true or false), `prs` (nodes as the viewer query gives
//! them), `pulls` and `issues` (by `owner/repo#number`, as `gh pr|issue view --json` gives them),
//! `diffs` (by `owner/repo#number`, as `gh pr diff` prints it; none: GitHub's "too large"), and
//! `runs` (by commit, as `gh run list` gives them), `workflow_runs` (by commit, as `GET
//! actions/runs?head_sha=` gives them) and `jobs` (by run id, as `GET actions/runs/<id>/jobs`; none:
//! GitHub's 404), `my_repos` (as `GET user/repos` gives them, `per_page` at most), `repo_runs` (by `owner/repo`, as `GET
//! actions/runs` with no commit gives them; none: GitHub's 404) and `run` (by run id, as `GET
//! actions/runs/<id>`; none: 404). Each call is added to DIR/calls.jsonl. DIR/slow holds milliseconds to
//! wait before answering; DIR/signed-out makes every call say gh is not signed in.

#![allow(clippy::too_many_lines)]

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, args) = match args.split_first() {
        Some((flag, rest)) if flag == "--fake-dir" && !rest.is_empty() => {
            (PathBuf::from(&rest[0]), rest[1..].to_vec())
        }
        _ => {
            eprintln!("usage: fake_gh --fake-dir DIR ARGS…");
            std::process::exit(2);
        }
    };
    let mut input = String::new();
    if args.iter().any(|arg| arg == "--body-file") {
        let _ = std::io::stdin().read_to_string(&mut input);
    }
    log(&dir, &args, &input);
    if let Ok(slow) = std::fs::read_to_string(dir.join("slow"))
        && let Ok(millis) = slow.trim().parse::<u64>()
    {
        std::thread::sleep(std::time::Duration::from_millis(millis));
    }
    if dir.join("signed-out").exists() {
        eprintln!("To get started with GitHub CLI, please run:  gh auth login");
        std::process::exit(4);
    }
    if dir.join("garbage").exists() {
        println!("<html>a proxy's page</html>");
        return;
    }
    let mut world = read_world(&dir);
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["api", "-X", "PATCH", path] => {
            let id = path.trim_start_matches("notifications/threads/");
            if let Some(rows) = world["notifications"].as_array_mut() {
                for row in rows.iter_mut().filter(|row| row["id"] == id) {
                    row["unread"] = json!(false);
                }
            }
            write_world(&dir, &world);
        }
        ["api", "graphql", "-f", _] => {
            if let Some(errors) = world.get("graphql_errors") {
                print(&json!({"data": null, "errors": errors}));
                return;
            }
            let me = world["me"].clone();
            print(
                &json!({"data": {"viewer": {"login": me, "pullRequests": {"nodes": world["prs"]}}}}),
            );
        }
        ["api", path] if path.starts_with("notifications?") => {
            let participating = path.contains("participating=true");
            let rows: Vec<Value> = world["notifications"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|row| !participating || row["participating"] == true)
                .cloned()
                .collect();
            print(&Value::Array(rows));
        }
        ["api", path] if path.starts_with("user/repos?") => {
            // As GitHub: `per_page` of them at most.
            let most = path
                .split(['?', '&'])
                .find_map(|pair| pair.strip_prefix("per_page="))
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(30);
            let repos: Vec<Value> = world
                .get("my_repos")
                .and_then(Value::as_array)
                .map(|repos| repos.iter().take(most).cloned().collect())
                .unwrap_or_default();
            print(&json!(repos));
        }
        ["api", path] if path.starts_with("repos/") => {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            let parts: Vec<&str> = route.split('/').collect();
            match parts.as_slice() {
                ["repos", owner, name, "actions", "runs"] if !query.contains("head_sha=") => {
                    let Some(runs) = world["repo_runs"].get(format!("{owner}/{name}")).cloned()
                    else {
                        eprintln!("gh: Not Found (HTTP 404)");
                        std::process::exit(1);
                    };
                    let count = runs.as_array().map_or(0, Vec::len);
                    print(&json!({"total_count": count, "workflow_runs": runs}));
                }
                ["repos", _, _, "actions", "runs", id] => {
                    let Some(run) = world["run"].get(*id).cloned() else {
                        eprintln!("gh: Not Found (HTTP 404)");
                        std::process::exit(1);
                    };
                    print(&run);
                }
                ["repos", _, _, "actions", "runs"] => {
                    let sha = query
                        .split('&')
                        .find_map(|pair| pair.strip_prefix("head_sha="))
                        .unwrap_or_default();
                    let runs = world["workflow_runs"]
                        .get(sha)
                        .cloned()
                        .unwrap_or(json!([]));
                    let count = runs.as_array().map_or(0, Vec::len);
                    print(&json!({"total_count": count, "workflow_runs": runs}));
                }
                ["repos", _, _, "actions", "runs", id, "jobs"] => {
                    let Some(jobs) = world["jobs"].get(*id).cloned() else {
                        eprintln!("gh: Not Found (HTTP 404)");
                        std::process::exit(1);
                    };
                    let count = jobs.as_array().map_or(0, Vec::len);
                    print(&json!({"total_count": count, "jobs": jobs}));
                }
                other => {
                    eprintln!("fake_gh does not know the address {other:?}");
                    std::process::exit(2);
                }
            }
        }
        [
            kind @ ("pr" | "issue"),
            "view",
            number,
            "-R",
            repo,
            "--json",
            fields,
        ] => {
            let key = format!("{repo}#{number}");
            let book = if *kind == "pr" { "pulls" } else { "issues" };
            if let Some(found) = world[book].get(&key) {
                // As gh: the fields asked, no others.
                let asked: serde_json::Map<String, Value> = fields
                    .split(',')
                    .filter_map(|field| Some((field.to_owned(), found.get(field)?.clone())))
                    .collect();
                print(&Value::Object(asked));
            } else {
                let what = if *kind == "pr" {
                    "PullRequest"
                } else {
                    "Issue"
                };
                eprintln!(
                    "GraphQL: Could not resolve to a {what} with the number of {number}. (repository.{})",
                    if *kind == "pr" {
                        "pullRequest"
                    } else {
                        "issue"
                    }
                );
                std::process::exit(1);
            }
        }
        [
            kind @ ("pr" | "issue"),
            "comment",
            number,
            "-R",
            repo,
            "--body-file",
            "-",
        ] => {
            let key = format!("{repo}#{number}");
            let book = if *kind == "pr" { "pulls" } else { "issues" };
            let me = world["me"].clone();
            let Some(found) = world[book].get_mut(&key) else {
                eprintln!("no {key}");
                std::process::exit(1);
            };
            if let Some(comments) = found["comments"].as_array_mut() {
                comments.push(json!({"author": {"login": me}, "body": input,
                                     "createdAt": "2026-12-01T10:00:00Z"}));
            }
            write_world(&dir, &world);
            println!("https://github.com/{repo}/pull/{number}#issuecomment-1");
        }
        ["pr", "review", number, "-R", repo, "--approve"] => {
            let key = format!("{repo}#{number}");
            let me = world["me"].clone();
            if let Some(reviews) = world["pulls"]
                .get_mut(&key)
                .and_then(|pr| pr["reviews"].as_array_mut())
            {
                reviews.push(
                    json!({"author": {"login": me}, "state": "APPROVED", "body": "",
                                    "submittedAt": "2026-12-01T10:00:00Z"}),
                );
            }
            write_world(&dir, &world);
        }
        ["pr", "diff", number, "-R", repo, "--color", "never"] => {
            let Some(diff) = world["diffs"][format!("{repo}#{number}")].as_str() else {
                eprintln!(
                    "could not find pull request diff: HTTP 406: Sorry, the diff exceeded the maximum number of lines (20000)"
                );
                std::process::exit(1);
            };
            print!("{diff}");
        }
        ["run", "list", "-R", _, "--commit", sha, "--json", _] => {
            print(world["runs"].get(*sha).unwrap_or(&json!([])));
        }
        ["run", "rerun", _, "--failed", "-R", _] => {}
        other => {
            eprintln!("fake_gh does not know {other:?}");
            std::process::exit(2);
        }
    }
}

fn print(value: &Value) {
    println!("{value}");
}

/// Two pretend gh run at once (a round's reads, a mark sent in the background): one may change
/// the world while the other reads it. The world is written whole beside it and put in its place,
/// and a read that still finds it unreadable (put in place on Windows while open) tries again.
const TRIES: u32 = 50;

fn read_world(dir: &Path) -> Value {
    for _ in 0..TRIES {
        let read = std::fs::read_to_string(dir.join("world.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        if let Some(world) = read {
            return world;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    json!({})
}

fn write_world(dir: &Path, world: &Value) {
    let beside = dir.join(format!("world.json.{}", std::process::id()));
    if std::fs::write(&beside, world.to_string()).is_err() {
        return;
    }
    for _ in 0..TRIES {
        if std::fs::rename(&beside, dir.join("world.json")).is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = std::fs::remove_file(&beside);
}

fn log(dir: &Path, args: &[String], input: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls.jsonl"))
    {
        let proxy = std::env::var("HTTPS_PROXY").ok();
        // One write for the whole line: two calls at once (a round's two reads) append to the
        // same file, and a line written in pieces could be cut by the other's.
        let mut line = json!({"args": args, "input": input, "proxy": proxy}).to_string();
        line.push('\n');
        let _ = file.write_all(line.as_bytes());
    }
}
