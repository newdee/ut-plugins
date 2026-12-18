//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), with a pretend tailscale (`examples/fake_tailscale.rs`) behind it.
//! Every machine, address and person here is made up.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, RowGetParams,
    StartedFor, StatsGetParams, Tone,
};
use unifyterm_plugin::wire::{GetRow, GetStats, ListRows, Notice, RunAction};

/// The longest a test waits for what the plugin says unasked.
const WAIT: Duration = Duration::from_secs(15);
const AT: &str = "2026-12-01T09:00:00Z";
const NEVER: &str = "0001-01-01T00:00:00Z";

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-tailscale").to_owned()
}

fn fake_tailscale() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_unifyterm-tailscale"))
        .parent()
        .expect("its folder")
        .join("examples")
        .join(format!("fake_tailscale{}", std::env::consts::EXE_SUFFIX))
}

/// A peer as `tailscale status --json` gives one.
fn peer(id: &str, name: &str, os: &str, n: u8, online: bool, user: u64) -> Value {
    json!({"ID": id, "PublicKey": format!("nodekey:{id}"), "HostName": name,
           "DNSName": format!("{name}.example.ts.net."), "OS": os, "UserID": user,
           "TailscaleIPs": [format!("100.64.0.{n}"), format!("fd7a:115c:a1e0::{n}")],
           "AllowedIPs": [format!("100.64.0.{n}/32")], "CurAddr": "", "Relay": "fra",
           "RxBytes": 4096, "TxBytes": 1024, "Created": "2026-01-02T03:04:05Z",
           "LastSeen": if online { NEVER } else { AT }, "Online": online, "ExitNode": false,
           "ExitNodeOption": false, "Active": online, "KeyExpiry": "2027-01-01T00:00:00Z"})
}

/// The tailnet: atlas (this machine, Windows); birch (online, direct), cedar (online, through
/// the relay), dune-phone (offline), ember (online, tagged, an exit node and a route), fjord
/// (offline, its key expired).
fn world() -> Value {
    let mut birch = peer("n1", "birch", "linux", 2, true, 1);
    birch["CurAddr"] = json!("192.0.2.10:41641");
    let cedar = peer("n2", "cedar", "macOS", 3, true, 2);
    let dune = peer("n3", "dune-phone", "iOS", 4, false, 1);
    let mut ember = peer("n4", "ember", "linux", 5, true, 3);
    ember["CurAddr"] = json!("192.0.2.20:41641");
    ember["Tags"] = json!(["tag:server"]);
    ember["ExitNodeOption"] = json!(true);
    ember["PrimaryRoutes"] = json!(["10.0.0.0/24"]);
    let mut fjord = peer("n5", "fjord", "linux", 6, false, 1);
    fjord["KeyExpiry"] = json!("2026-11-01T00:00:00Z");
    fjord["LastSeen"] = json!("2026-10-31T23:00:00Z");
    json!({"Version": "1.90.0", "BackendState": "Running", "TUN": true, "HaveNodeKey": true,
           "TailscaleIPs": ["100.64.0.1", "fd7a:115c:a1e0::1"], "MagicDNSSuffix": "example.ts.net",
           "CurrentTailnet": {"Name": "example.com", "MagicDNSSuffix": "example.ts.net", "MagicDNSEnabled": true},
           "Self": {"ID": "n0", "HostName": "atlas", "DNSName": "atlas.example.ts.net.", "OS": "windows",
                    "UserID": 1, "TailscaleIPs": ["100.64.0.1", "fd7a:115c:a1e0::1"], "Online": true,
                    "Created": "2026-01-01T00:00:00Z", "LastSeen": NEVER},
           "Peer": {"nodekey:n1": birch, "nodekey:n2": cedar, "nodekey:n3": dune,
                    "nodekey:n4": ember, "nodekey:n5": fjord},
           "User": {"1": {"ID": 1, "LoginName": "lin@example.com", "DisplayName": "Lin"},
                    "2": {"ID": 2, "LoginName": "kai@example.com", "DisplayName": "Kai"},
                    "3": {"ID": 3, "LoginName": "tagged-devices", "DisplayName": "Tagged Devices"}},
           "Health": null})
}

struct Fixture {
    folder: tempfile::TempDir,
    host: Host,
}

impl Fixture {
    fn new(world: &Value) -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::create_dir_all(folder.path().join("ts")).expect("the pretend's folder");
        let fixture = Self {
            folder,
            host: Host::new("tailscale", None),
        };
        fixture.set_world(world);
        std::fs::write(
            fixture.ts().join("ping.json"),
            json!({"100.64.0.2": "pong from birch (100.64.0.2) via 192.0.2.10:41641 in 12ms",
                   "100.64.0.3": "pong from cedar (100.64.0.3) via DERP(fra) in 31ms"})
            .to_string(),
        )
        .expect("pings");
        fixture
    }

    fn ts(&self) -> PathBuf {
        self.folder.path().join("ts")
    }

    fn set_world(&self, world: &Value) {
        // Written whole, then put in place: a read never sees half of it.
        let new = self.ts().join("status.json.new");
        std::fs::write(&new, world.to_string()).expect("written");
        std::fs::rename(&new, self.ts().join("status.json")).expect("in place");
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.ts().join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn start(&self, settings: &Value, started_for: StartedFor, version: &str) -> Client {
        let mut all = json!({"tailscale": [fake_tailscale().to_string_lossy(), "--fake-dir",
                                           self.ts().to_string_lossy()]});
        for (key, value) in settings.as_object().expect("settings").clone() {
            all[key] = value;
        }
        let params = InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: version.into(),
                os: std::env::consts::OS.into(),
            },
            data_dir: self.folder.path().join("data"),
            settings: all,
            proxy: None,
            locale: "en".into(),
            started_for,
        };
        let (client, left_out) =
            Client::start(&[plugin()], &params, self.host.clone()).expect("started and greeted");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        client
    }
}

/// The machines' rows, asked once.
fn rows_once(
    client: &mut Client,
    filter: Option<&str>,
    query: Option<&str>,
) -> anyhow::Result<Vec<Row>> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: "machines".into(),
            filter: filter.map(str::to_owned),
            query: query.map(str::to_owned),
            cursor: None,
        })
        .map(|list| list.rows)
}

/// The machines' rows, asked again while the first read is still going, as UnifyTerm asks again:
/// on a busy machine the first read may take longer than one answer waits.
fn rows(
    client: &mut Client,
    filter: Option<&str>,
    query: Option<&str>,
) -> anyhow::Result<Vec<Row>> {
    let until = Instant::now() + WAIT;
    loop {
        match rows_once(client, filter, query) {
            Err(error)
                if format!("{error:#}").contains("Reading Tailscale") && Instant::now() < until =>
            {
                client.notices(Duration::from_millis(200));
            }
            asked => return asked,
        }
    }
}

/// `rows/list` as the plugin answers it, the filters' counts too (UnifyTerm 0.32's; the client
/// here is older and leaves them out).
struct RowsAsSent;

impl unifyterm_plugin::wire::Call for RowsAsSent {
    const METHOD: &'static str = "rows/list";
    type Params = ItemsListParams;
    type Answer = Value;
}

/// The counts beside the filters, with `query`.
fn counts(client: &mut Client, query: Option<&str>) -> Value {
    client
        .call::<RowsAsSent>(&ItemsListParams {
            view: "machines".into(),
            filter: None,
            query: query.map(str::to_owned),
            cursor: None,
        })
        .expect("listed")["counts"]
        .clone()
}

fn ids(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|row| row.id.as_str()).collect()
}

fn act(client: &mut Client, action: &str, item: Option<&str>) -> anyhow::Result<ActionDone> {
    client.call_waiting::<RunAction>(
        &ActionRunParams {
            action: action.into(),
            view: "machines".into(),
            item: item.map(str::to_owned),
            message: None,
            compose: None,
            form: None,
            items: None,
        },
        Duration::from_mins(1),
    )
}

fn details(client: &mut Client, id: &str) -> anyhow::Result<Vec<(String, String)>> {
    let row = client.call::<GetRow>(&RowGetParams {
        view: "machines".into(),
        id: id.into(),
    })?;
    let row = serde_json::to_value(row).expect("JSON");
    Ok(row["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .map(|field| {
            (
                field["label"].as_str().unwrap_or_default().to_owned(),
                field["value"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect())
}

/// What the plugin says unasked until `done` holds of all of it.
fn notices_until(client: &mut Client, done: impl Fn(&[Notice]) -> bool) -> Vec<Notice> {
    let until = Instant::now() + WAIT;
    let mut all = Vec::new();
    while !done(&all) {
        assert!(
            Instant::now() < until,
            "not said in time; said: {all:?}; stderr: {:?}",
            client.said()
        );
        all.extend(client.notices(Duration::from_millis(100)));
    }
    all
}

fn notes(notices: &[Notice]) -> Vec<(Option<String>, String, String)> {
    notices
        .iter()
        .filter_map(|notice| match notice {
            Notice::Notify(note) => {
                Some((note.item.clone(), note.title.clone(), note.body.clone()))
            }
            _ => None,
        })
        .collect()
}

/// The machines' reads the pretend was asked for.
fn reads(fixture: &Fixture) -> usize {
    fixture
        .calls()
        .iter()
        .filter(|call| call.contains("status"))
        .count()
}

/// Wakes the reads and waits until the pretend has been read `more` more times and the plugin
/// has said what came of it.
fn read_again(client: &mut Client, fixture: &Fixture, more: usize) -> Vec<Notice> {
    let mut said = Vec::new();
    for _ in 0..more {
        let before = reads(fixture);
        act(client, "refresh", None).expect("R");
        let until = Instant::now() + WAIT;
        while reads(fixture) == before {
            assert!(Instant::now() < until, "not read again");
            said.extend(client.notices(Duration::from_millis(50)));
        }
        // What came of the read is said just after it: taken until nothing more comes.
        loop {
            let more = client.notices(Duration::from_millis(300));
            if more.is_empty() {
                break;
            }
            said.extend(more);
        }
    }
    said
}

/// Started for the web page: it says so, reads nothing until asked, keeps what it read
/// within its refresh, reads again on refresh, and tells nothing (no status, no notes) even when a
/// machine went away.
#[test]
fn a_run_for_the_web_page_reads_when_asked_and_tells_nothing() {
    use ut_testkit::web::{WebRun, methods};
    let fixture = Fixture::new(&world());
    let settings = json!({"tailscale": [fake_tailscale().to_string_lossy(), "--fake-dir",
                                        fixture.ts().to_string_lossy()],
                          "refresh_seconds": 600, "notify": true});
    let program = PathBuf::from(plugin());
    let mut web = WebRun::start(&program, &fixture.folder.path().join("data"), &settings);
    assert_eq!(web.manifest["startedFor"], "web");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(reads(&fixture), 0, "nothing read until asked");
    let machines = |web: &mut WebRun| {
        web.call("rows/list", &json!({"view": "machines"}))
            .expect("listed")["rows"]
            .as_array()
            .map_or(0, Vec::len)
    };
    let shown = machines(&mut web);
    assert!(shown > 1, "read when asked");
    let mut fewer = world();
    fewer["Peer"]
        .as_object_mut()
        .expect("peers")
        .retain(|_, peer| peer["HostName"] != "birch");
    fixture.set_world(&fewer);
    assert_eq!(machines(&mut web), shown, "kept within the refresh");
    web.call(
        "action/run",
        &json!({"action": "refresh", "view": "machines"}),
    )
    .expect("refreshed");
    assert_eq!(machines(&mut web), shown - 1, "read again on refresh");
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn unifyterm_0_26_shows_the_machines_this_one_first() {
    use unifyterm_plugin::manifest::Component;
    let fixture = Fixture::new(&world());
    let mut client = fixture.start(&json!({}), StartedFor::Window, "0.26.0");
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new());
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    let view = &manifest["views"][0];
    assert_eq!(view["id"], "machines");
    assert_eq!(view["kind"], "table");
    assert_eq!(view["agents"], "read");
    assert_eq!(
        client.manifest.views[0].components,
        [
            Component::Stats {
                follows: unifyterm_plugin::manifest::Follows::View
            },
            Component::Table {
                tree: unifyterm_plugin::manifest::Tree::No
            },
            Component::Detail
        ]
    );
    let keys: Vec<String> = manifest["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .map(|action| {
            format!(
                "{} {}",
                action["id"].as_str().unwrap_or_default(),
                action["key"].as_str().unwrap_or_default()
            )
        })
        .collect();
    assert_eq!(keys, ["ping p", "ssh c", "web w", "refresh R"]);

    let all = rows(&mut client, None, None).expect("rows");
    assert_eq!(
        ids(&all),
        ["n0", "n1", "n2", "n4", "n3", "n5"],
        "this, online by name, offline last seen first"
    );
    let cells = |id: &str| {
        serde_json::to_value(&all.iter().find(|row| row.id == id).expect("row").cells)
            .expect("JSON")
    };
    assert_eq!(
        cells("n0"),
        json!({"name": "atlas", "state": {"text": "this machine", "color": "blue"}, "os": "windows",
               "address": "100.64.0.1", "connection": "", "owner": "lin@example.com"})
    );
    assert_eq!(cells("n1")["connection"], "direct");
    assert_eq!(cells("n2")["connection"], "relay fra");
    assert_eq!(cells("n2")["owner"], "kai@example.com");
    assert_eq!(cells("n4")["owner"], "tag:server");
    assert_eq!(cells("n3")["state"], "offline");
    assert_eq!(cells("n3")["seen"], 1_796_115_600_000_i64);
    assert_eq!(cells("n5")["state"]["text"], "key expired");
    let row_json = serde_json::to_value(&all).expect("JSON");
    assert_eq!(row_json[4]["tone"], "faint");
    assert_eq!(row_json[5]["tone"], "red");

    assert_eq!(
        ids(&rows(&mut client, Some("Online"), None).expect("rows")),
        ["n0", "n1", "n2", "n4"]
    );
    assert_eq!(
        ids(&rows(&mut client, Some("Offline"), None).expect("rows")),
        ["n3", "n5"]
    );
    assert_eq!(
        ids(&rows(&mut client, None, Some("MACOS")).expect("rows")),
        ["n2"]
    );
    assert_eq!(
        ids(&rows(&mut client, None, Some("100.64.0.5")).expect("rows")),
        ["n4"]
    );
    assert_eq!(
        ids(&rows(&mut client, None, Some("kai@")).expect("rows")),
        ["n2"]
    );
    // The counts beside the filters, as sent: the machines each filter shows.
    assert_eq!(
        counts(&mut client, None),
        json!({"All": 6, "Online": 4, "Offline": 2})
    );
    for query in [Some("MACOS"), Some("100.64.0.5"), Some("found by nothing")] {
        let counts = counts(&mut client, query);
        for filter in ["All", "Online", "Offline"] {
            let shown = rows(&mut client, Some(filter), query).expect("rows").len();
            assert_eq!(counts[filter], shown, "{filter} {query:?}: {counts}");
        }
    }

    let stats = client
        .call::<GetStats>(&StatsGetParams {
            view: "machines".into(),
            filter: None,
            item: None,
        })
        .expect("numbers");
    let stats = serde_json::to_value(stats).expect("JSON");
    let shown: Vec<String> = stats["stats"]
        .as_array()
        .expect("stats")
        .iter()
        .map(|stat| {
            format!(
                "{} {}",
                stat["label"].as_str().unwrap_or_default(),
                stat["value"]
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            "Online 3",
            "Offline 2",
            "Direct 2",
            "Relayed 1",
            "Keys expired 1"
        ]
    );

    let ember = details(&mut client, "n4").expect("details");
    let labels: Vec<&str> = ember.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "State",
            "DNS name",
            "Addresses",
            "OS",
            "Owner",
            "Tags",
            "Connection",
            "Added",
            "Key expires",
            "Exit node",
            "Subnet routes",
            "Received",
            "Sent"
        ]
    );
    let value = |label: &str| {
        ember
            .iter()
            .find(|(l, _)| l == label)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    assert_eq!(value("Connection"), "direct 192.0.2.20:41641");
    assert_eq!(value("Addresses"), "100.64.0.5, fd7a:115c:a1e0::5");
    assert_eq!(value("Exit node"), "offered");
    assert_eq!(value("Subnet routes"), "10.0.0.0/24");
    assert_eq!(value("Received"), "4.0 KiB");
    assert!(
        details(&mut client, "n9")
            .expect_err("none")
            .to_string()
            .contains("No such machine")
    );
    client.shutdown();
}

#[test]
fn a_machine_is_told_online_or_offline_once_two_reads_agree() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start(&json!({}), StartedFor::Window, "0.26.0");
    rows(&mut client, None, None).expect("rows");
    let first = client.notices(Duration::from_millis(300));
    assert!(
        notes(&first).is_empty(),
        "the first read is taken as it is: {first:?}"
    );

    let mut changed = world();
    changed["Peer"]["nodekey:n1"]["Online"] = json!(false);
    changed["Peer"]["nodekey:n3"]["Online"] = json!(true);
    fixture.set_world(&changed);
    let once = read_again(&mut client, &fixture, 1);
    assert!(notes(&once).is_empty(), "one read is not enough: {once:?}");
    assert!(
        once.iter()
            .any(|n| matches!(n, Notice::ViewChanged(c) if c.view == "machines")),
        "{once:?}"
    );
    let twice = read_again(&mut client, &fixture, 1);
    assert_eq!(
        notes(&twice),
        [
            (Some("n3".into()), "dune-phone".into(), "is online".into()),
            (Some("n1".into()), "birch".into(), "is offline".into())
        ]
    );
    let again = read_again(&mut client, &fixture, 2);
    assert!(notes(&again).is_empty(), "told once: {again:?}");

    // Four at once: one note.
    let mut all_off = changed.clone();
    for key in ["nodekey:n2", "nodekey:n3", "nodekey:n4"] {
        all_off["Peer"][key]["Online"] = json!(false);
    }
    all_off["Peer"]["nodekey:n5"]["Online"] = json!(true);
    all_off["Peer"]["nodekey:n1"]["Online"] = json!(true);
    fixture.set_world(&all_off);
    let said = read_again(&mut client, &fixture, 2);
    assert_eq!(
        notes(&said),
        [
            (Some("n1".into()), "birch".into(), "is online".into()),
            (Some("n5".into()), "fjord".into(), "is online".into()),
            (Some("n3".into()), "dune-phone".into(), "is offline".into()),
            (Some("n2".into()), "cedar".into(), "is offline".into()),
            (Some("n4".into()), "ember".into(), "is offline".into())
        ],
        "three each way: one by one; online by name, offline the last seen first"
    );
    let mut five_on = all_off.clone();
    for key in ["nodekey:n2", "nodekey:n3", "nodekey:n4"] {
        five_on["Peer"][key]["Online"] = json!(true);
    }
    five_on["Peer"]["nodekey:n1"]["Online"] = json!(false);
    five_on["Peer"]["nodekey:n5"]["Online"] = json!(false);
    fixture.set_world(&five_on);
    read_again(&mut client, &fixture, 1);
    let mut six = five_on.clone();
    six["Peer"]["nodekey:n1"]["Online"] = json!(true);
    six["Peer"]["nodekey:n5"]["Online"] = json!(true);
    six["Peer"]["nodekey:n6"] = peer("n6", "grove", "linux", 7, true, 1);
    fixture.set_world(&six);
    // n1 and n5 went back after one read: not told; n2, n3, n4 told after two; grove is new.
    let said = read_again(&mut client, &fixture, 2);
    assert_eq!(
        notes(&said),
        [
            (Some("n2".into()), "cedar".into(), "is online".into()),
            (Some("n3".into()), "dune-phone".into(), "is online".into()),
            (Some("n4".into()), "ember".into(), "is online".into())
        ]
    );
    client.shutdown();
}

#[test]
fn many_machines_at_once_are_one_note_and_the_settings_choose_who_is_told() {
    let mut five = world();
    five["Peer"]["nodekey:n6"] = peer("n6", "grove", "linux", 7, true, 1);
    let fixture = Fixture::new(&five);
    let mut client = fixture.start(&json!({}), StartedFor::Window, "0.26.0");
    rows(&mut client, None, None).expect("rows");
    let mut four_off = five.clone();
    for key in ["nodekey:n1", "nodekey:n2", "nodekey:n4", "nodekey:n6"] {
        four_off["Peer"][key]["Online"] = json!(false);
    }
    fixture.set_world(&four_off);
    let said = read_again(&mut client, &fixture, 2);
    assert_eq!(
        notes(&said),
        [(
            None,
            "4 machines are offline".into(),
            "birch, cedar, ember, grove".into()
        )]
    );
    client.shutdown();

    let fixture = Fixture::new(&world());
    let mut client = fixture.start(
        &json!({"notify_machines": ["CEDAR"]}),
        StartedFor::Window,
        "0.26.0",
    );
    rows(&mut client, None, None).expect("rows");
    let mut two_off = world();
    two_off["Peer"]["nodekey:n1"]["Online"] = json!(false);
    two_off["Peer"]["nodekey:n2"]["Online"] = json!(false);
    fixture.set_world(&two_off);
    let said = read_again(&mut client, &fixture, 2);
    assert_eq!(
        notes(&said),
        [(Some("n2".into()), "cedar".into(), "is offline".into())]
    );
    client.shutdown();

    let fixture = Fixture::new(&world());
    let mut client = fixture.start(&json!({"notify": false}), StartedFor::Window, "0.26.0");
    rows(&mut client, None, None).expect("rows");
    fixture.set_world(&two_off);
    let said = read_again(&mut client, &fixture, 2);
    assert!(notes(&said).is_empty(), "{said:?}");
    client.shutdown();
}

#[test]
fn ping_ssh_and_the_admin_console() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start(&json!({}), StartedFor::Window, "0.26.0");
    rows(&mut client, None, None).expect("rows");
    let pong = act(&mut client, "ping", Some("n1")).expect("ping");
    assert_eq!(
        pong.note.as_deref(),
        Some("birch: pong from birch (100.64.0.2) via 192.0.2.10:41641 in 12ms")
    );
    let relayed = act(&mut client, "ping", Some("n2")).expect("a pong through the relay");
    assert_eq!(
        relayed.note.as_deref(),
        Some("cedar: pong from cedar (100.64.0.3) via DERP(fra) in 31ms")
    );
    let silent = act(&mut client, "ping", Some("n3"))
        .expect_err("no answer")
        .to_string();
    assert!(
        silent.contains("No answer (dune-phone): ping \"100.64.0.4\" timed out"),
        "{silent}"
    );
    assert!(
        fixture.calls().iter().any(|call| call
            == r#"["ping","--c","1","--timeout","5s","--until-direct=false","--","100.64.0.2"]"#),
        "{:?}",
        fixture.calls()
    );
    let ssh = act(&mut client, "ssh", Some("n2")).expect("ssh");
    let tab = serde_json::to_value(ssh.tab).expect("JSON");
    assert_eq!(
        tab,
        json!({"title": "cedar", "command": ["ssh", "--", "cedar.example.ts.net"]})
    );
    fixture.host.acted();
    let opened = act(&mut client, "web", Some("n4")).expect("web");
    assert_eq!(opened.note.as_deref(), Some("Opened"));
    assert_eq!(
        fixture.host.opens(),
        ["https://login.tailscale.com/admin/machines/100.64.0.5"]
    );
    assert!(
        act(&mut client, "ping", Some("n9"))
            .expect_err("none")
            .to_string()
            .contains("No such machine")
    );
    client.shutdown();

    let fixture = Fixture::new(&world());
    let mut client = fixture.start(
        &json!({"ssh": ["tailscale", "ssh"]}),
        StartedFor::Window,
        "0.26.0",
    );
    let ssh = act(&mut client, "ssh", Some("n1")).expect("ssh");
    let tab = serde_json::to_value(ssh.tab).expect("JSON");
    assert_eq!(
        tab["command"],
        json!(["tailscale", "ssh", "--", "birch.example.ts.net"])
    );
    client.shutdown();
}

#[test]
fn a_stopped_or_unreachable_daemon_is_said_and_what_was_read_still_acts() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start(&json!({}), StartedFor::Window, "0.26.0");
    rows(&mut client, None, None).expect("rows");
    let fine = notices_until(&mut client, |n| {
        n.iter()
            .any(|n| matches!(n, Notice::Status(s) if s.tone == Tone::Fine))
    });
    assert!(
        fine.iter()
            .any(|n| matches!(n, Notice::Status(s) if s.text == "Connected · example.com")),
        "{fine:?}"
    );

    std::fs::write(fixture.ts().join("down"), "").expect("down");
    let said = read_again(&mut client, &fixture, 1);
    assert!(said.iter().any(|n| matches!(n, Notice::Status(s) if s.tone == Tone::Wrong && s.text.contains("failed to connect to local tailscaled"))), "{said:?}");
    let refused = rows(&mut client, None, None)
        .expect_err("refused")
        .to_string();
    assert!(
        refused.contains("Tailscale could not be read: failed to connect"),
        "{refused}"
    );
    // UnifyTerm keeps showing the rows: their actions still find their machines.
    let ssh = act(&mut client, "ssh", Some("n1")).expect("ssh");
    assert!(ssh.tab.is_some());
    std::fs::remove_file(fixture.ts().join("down")).expect("up");

    let mut stopped = world();
    stopped["BackendState"] = json!("Stopped");
    stopped["Peer"] = Value::Null;
    fixture.set_world(&stopped);
    read_again(&mut client, &fixture, 1);
    let refused = rows(&mut client, None, None)
        .expect_err("refused")
        .to_string();
    assert!(
        refused.contains("Tailscale is stopped: run tailscale up"),
        "{refused}"
    );
    let mut login = world();
    login["BackendState"] = json!("NeedsLogin");
    fixture.set_world(&login);
    read_again(&mut client, &fixture, 1);
    let refused = rows(&mut client, None, None)
        .expect_err("refused")
        .to_string();
    assert!(
        refused.contains("Tailscale needs you to log in"),
        "{refused}"
    );

    fixture.set_world(&world());
    let back = read_again(&mut client, &fixture, 1);
    assert!(
        back.iter()
            .any(|n| matches!(n, Notice::Status(s) if s.tone == Tone::Fine)),
        "{back:?}"
    );
    assert_eq!(rows(&mut client, None, None).expect("rows").len(), 6);
    // Stopped and started again is no news: the machines' states were not read meanwhile.
    let after = read_again(&mut client, &fixture, 2);
    assert!(notes(&after).is_empty(), "{after:?}");
    client.shutdown();
}

#[test]
fn older_hosts_agents_and_a_check() {
    for (version, numbers, agents) in [
        ("0.15.0", false, false),
        ("0.22.0", false, true),
        ("0.25.0", true, true),
    ] {
        let fixture = Fixture::new(&world());
        let mut client = fixture.start(&json!({}), StartedFor::Window, version);
        let manifest = serde_json::to_value(&client.manifest).expect("JSON");
        assert_eq!(
            manifest["views"][0]["agents"] == "read",
            agents,
            "{version}"
        );
        assert_eq!(
            manifest["views"][0].get("components").is_some(),
            numbers,
            "{version}"
        );
        assert_eq!(
            rows(&mut client, None, None).expect("rows").len(),
            6,
            "{version}"
        );
        let stats = client.call::<GetStats>(&StatsGetParams {
            view: "machines".into(),
            filter: None,
            item: None,
        });
        assert_eq!(stats.is_ok(), numbers, "{version}: {stats:?}");
        client.shutdown();
    }

    // For agents: read when asked, at most every refresh_seconds, nothing said unasked.
    let fixture = Fixture::new(&world());
    let mut client = fixture.start(&json!({}), StartedFor::Tools, "0.26.0");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(reads(&fixture), 0, "nothing read before it is asked");
    assert_eq!(rows(&mut client, None, None).expect("rows").len(), 6);
    assert_eq!(
        rows(&mut client, Some("Offline"), None)
            .expect("rows")
            .len(),
        2
    );
    assert_eq!(reads(&fixture), 1, "read once within refresh_seconds");
    act(&mut client, "refresh", None).expect("R");
    rows(&mut client, None, None).expect("rows");
    assert_eq!(reads(&fixture), 2, "R: read at the next ask");
    let said = client.notices(Duration::from_millis(300));
    assert!(notes(&said).is_empty(), "{said:?}");
    client.shutdown();

    let fixture = Fixture::new(&world());
    let client = fixture.start(&json!({}), StartedFor::Check, "0.26.0");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(reads(&fixture), 0, "a check reads nothing");
    client.shutdown();
}

#[test]
fn a_slow_tailscale_is_given_up_on_before_unifyterm_gives_up() {
    let fixture = Fixture::new(&world());
    std::fs::write(fixture.ts().join("slow"), "7000").expect("slow");
    let mut client = fixture.start(&json!({}), StartedFor::Window, "0.26.0");
    let began = Instant::now();
    let first = rows_once(&mut client, None, None);
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "{:?}",
        began.elapsed()
    );
    let said = first.expect_err("not read yet").to_string();
    assert!(
        said.contains("took more than 5s") || said.contains("Reading Tailscale"),
        "{said}"
    );
    std::fs::remove_file(fixture.ts().join("slow")).expect("fast again");
    let mut got = None;
    for _ in 0..50 {
        if let Ok(rows) = rows(&mut client, None, None) {
            got = Some(rows.len());
            break;
        }
        act(&mut client, "refresh", None).expect("R");
        client.notices(Duration::from_millis(200));
    }
    assert_eq!(got, Some(6));
    client.shutdown();
}

#[test]
fn the_same_world_gives_the_same_bytes() {
    let mut dumps = Vec::new();
    for _ in 0..3 {
        let fixture = Fixture::new(&world());
        let mut client = fixture.start(&json!({}), StartedFor::Window, "0.26.0");
        let mut dump = serde_json::to_string(&client.manifest).expect("JSON");
        for filter in [None, Some("Online"), Some("Offline")] {
            let all = rows(&mut client, filter, None).expect("rows");
            dump.push_str(&serde_json::to_string(&all).expect("JSON"));
            for row in &all {
                let shown = details(&mut client, &row.id).expect("details");
                dump.push_str(&serde_json::to_string(&shown).expect("JSON"));
            }
        }
        let stats = client
            .call::<GetStats>(&StatsGetParams {
                view: "machines".into(),
                filter: None,
                item: None,
            })
            .expect("numbers");
        dump.push_str(&serde_json::to_string(&stats).expect("JSON"));
        dumps.push(dump);
        client.shutdown();
    }
    assert!(dumps[0].len() > 1000);
    assert_eq!(dumps[0], dumps[1]);
    assert_eq!(dumps[1], dumps[2]);
}

#[test]
fn only_what_the_table_shows_is_news() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start(&json!({}), StartedFor::Window, "0.26.0");
    rows(&mut client, None, None).expect("rows");
    notices_until(&mut client, |n| {
        n.iter().any(|n| matches!(n, Notice::Status(_)))
    });
    let mut busier = world();
    busier["Peer"]["nodekey:n1"]["RxBytes"] = json!(999_999);
    busier["Peer"]["nodekey:n1"]["TxBytes"] = json!(888_888);
    fixture.set_world(&busier);
    let said = read_again(&mut client, &fixture, 2);
    assert!(
        said.is_empty(),
        "the traffic alone, and the same line: nothing said: {said:?}"
    );
    let mut moved = busier.clone();
    moved["Peer"]["nodekey:n2"]["CurAddr"] = json!("192.0.2.30:41641");
    fixture.set_world(&moved);
    let said = read_again(&mut client, &fixture, 1);
    assert_eq!(
        said.iter()
            .filter(|n| matches!(n, Notice::ViewChanged(c) if c.view == "machines"))
            .count(),
        1,
        "{said:?}"
    );
    assert!(
        !said.iter().any(|n| matches!(n, Notice::Status(_))),
        "{said:?}"
    );
    let cedar = rows(&mut client, None, Some("cedar")).expect("rows");
    assert_eq!(
        serde_json::to_value(&cedar[0].cells).expect("JSON")["connection"],
        "direct"
    );
    client.shutdown();
}

#[test]
fn many_presses_of_r_during_a_read_make_one_read_more() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start(&json!({}), StartedFor::Window, "0.26.0");
    rows(&mut client, None, None).expect("rows");
    assert_eq!(reads(&fixture), 1, "the first read");
    std::fs::write(fixture.ts().join("slow"), "800").expect("slow");
    act(&mut client, "refresh", None).expect("R");
    let until = Instant::now() + WAIT;
    while reads(&fixture) < 2 {
        assert!(Instant::now() < until, "R read: {:?}", fixture.calls());
        std::thread::sleep(Duration::from_millis(10));
    }
    // A call is written down as it starts: this read takes 800 ms more; four presses during it
    // are one read more, then 10 s of rest.
    for _ in 0..4 {
        act(&mut client, "refresh", None).expect("R");
    }
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(reads(&fixture), 3, "{:?}", fixture.calls());
    client.shutdown();
}
