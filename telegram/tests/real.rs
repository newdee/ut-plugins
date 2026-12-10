//! The plugin against Telegram itself, with no account: a session kept with no keys makes the
//! plugin connect, make a key with Telegram (MTProto's exchange) and ask who it is. Telegram's
//! answer (not signed in, or the made-up app id refused) shows that grammers' connection works in
//! this build. Run with `--include-ignored` where Telegram can be reached (`UT_TELEGRAM_PROXY`
//! names a SOCKS5 proxy when it is needed).

use std::time::{Duration, Instant};

use serde_json::json;
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{HostInfo, InitializeParams, StartedFor};
use unifyterm_plugin::wire::ListSources;
use unifyterm_secrets::{FILE, Keeper, Key};

const OWNER: &str = "plugin:telegram";

#[test]
#[ignore = "speaks to Telegram's servers"]
fn a_session_with_no_keys_reaches_telegram_and_is_told_it_is_not_signed_in() {
    let folder = tempfile::tempdir().expect("a folder");
    let data = folder.path().join("data");
    std::fs::create_dir_all(&data).expect("the plugin's folder");
    let account = json!({"phone": "+15550001234", "api_id": 1, "api_hash": "made-up-hash"});
    std::fs::write(data.join("account.json"), account.to_string()).expect("written");
    let keeper = || {
        Keeper::given(
            folder.path().join(FILE),
            Key::from_text("a long enough key for the tests").expect("a key"),
        )
    };
    keeper()
        .open()
        .expect("open")
        .set(
            OWNER,
            "telegram-session",
            r#"{"home_dc":2,"dc_options":{}}"#,
        )
        .expect("kept");
    let mut settings = json!({});
    if let Ok(proxy) = std::env::var("UT_TELEGRAM_PROXY") {
        settings["proxy"] = json!(proxy);
    }
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: "0.40.0".into(),
            os: std::env::consts::OS.into(),
            nerd_font: None,
            settings: serde_json::Map::new(),
        },
        data_dir: data,
        settings,
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let (mut client, _) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-telegram").to_owned()],
        &params,
        Host::new("telegram", Some(keeper())),
    )
    .expect("started");
    let began = Instant::now();
    let state = loop {
        let listed = client
            .call::<ListSources>(
                &serde_json::from_value(json!({"view": "account"})).expect("params"),
            )
            .expect("listed");
        let state = listed.sources[0]
            .state
            .as_ref()
            .map(|state| state.text.clone())
            .unwrap_or_default();
        if !state.contains("Connecting") || began.elapsed() > Duration::from_secs(40) {
            break state;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    println!("the account's state: {state}");
    assert!(
        state.contains("session ended") || state.contains("API_ID"),
        "Telegram answered: {state}"
    );
    client.shutdown();
}
