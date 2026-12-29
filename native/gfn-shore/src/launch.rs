use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::catalog::LaunchChoice;
use crate::core_rpc::CoreClient;

fn session_from(result: &Value) -> Value {
    result["session"].clone()
}

fn ready(status: i64) -> bool {
    status == 2 || status == 3
}

fn discover_existing_session(core: &mut CoreClient) -> Option<Value> {
    if let Ok(active) = core.request(
        "session.active.get",
        json!({}),
        Duration::from_secs(35),
    ) {
        let session = active["session"].clone();
        if ready(session["status"].as_i64().unwrap_or_default()) {
            return Some(session);
        }
    }
    let remote = core
        .request("session.remote.list", json!({}), Duration::from_secs(30))
        .ok()?;
    let candidates = remote["sessions"].as_array()?;
    let candidate = candidates
        .iter()
        .find(|entry| {
            ready(entry["status"].as_i64().unwrap_or_default())
                || entry["state"].as_str() == Some("running")
        })
        .or_else(|| candidates.first())?;
    let session_id = candidate["sessionId"].as_str()?;
    let params = json!({
        "sessionId": session_id,
        "streamingBaseUrl": candidate["streamingBaseUrl"],
        "appId": candidate["appId"].as_str().unwrap_or("0"),
        "recoveryMode": true
    });
    let claimed = core
        .request("session.claim", params, Duration::from_secs(35))
        .ok()?;
    let session = claimed["session"].clone();
    ready(session["status"].as_i64().unwrap_or_default()).then_some(session)
}

pub fn play(
    core: &mut CoreClient,
    choice: &LaunchChoice,
    region_name: &str,
) -> Result<(), String> {
    if let Some(session) = discover_existing_session(core) {
        println!("resuming existing session {}", session["sessionId"].as_str().unwrap_or("?"));
        return attach(core, session);
    }
    let detect = core.request("streamer.detect", json!({}), Duration::from_secs(60))?;
    let capabilities = detect["capabilities"].clone();
    let variant = choice.inspection["game"]["variants"]
        .as_array()
        .and_then(|variants| {
            variants
                .iter()
                .find(|item| item["id"].to_string().trim_matches('"') == choice.variant_id)
        })
        .cloned()
        .unwrap_or(Value::Null);
    let create_params = json!({
        "catalogAppId": choice.app_id,
        "appId": choice.variant_id,
        "variantId": choice.variant_id,
        "scope": choice.scope,
        "region": region_name,
        "runtimeCapabilities": capabilities,
        "maxEntitledFps": 60,
        "screenDpi": 96,
        "devicePixelRatio": 1,
        "storeLaunch": false,
        "title": choice.title,
        "accountLinked": variant["inLibrary"],
        "supportsInGameSettingsPersistence": variant["supportsInGameSettingsPersistence"]
    });
    let mut session = match core.request("session.create", create_params, Duration::from_secs(120)) {
        Ok(created) => session_from(&created),
        Err(error) => match discover_existing_session(core) {
            Some(recovered) => recovered,
            None => return Err(error),
        },
    };
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        let status = session["status"].as_i64().unwrap_or_default();
        if ready(status) {
            break;
        }
        if status == 7 {
            return Err(session["termination"]["message"]
                .as_str()
                .unwrap_or("CloudMatch terminated the session")
                .to_owned());
        }
        if Instant::now() >= deadline {
            return Err("timed out waiting for CloudMatch session allocation".to_owned());
        }
        println!("session status={status}; polling...");
        std::thread::sleep(Duration::from_secs(2));
        let poll = match core.request(
            "session.poll",
            json!({
                "sessionId": session["sessionId"],
                "streamingBaseUrl": session["streamingBaseUrl"]
            }),
            Duration::from_secs(60),
        ) {
            Ok(poll) => poll,
            Err(error) => {
                if let Some(recovered) = discover_existing_session(core) {
                    println!("recovered active session after poll error");
                    return attach(core, recovered);
                }
                return Err(error);
            }
        };
        session = session_from(&poll);
    }
    attach(core, session)
}

fn attach(core: &mut CoreClient, session: Value) -> Result<(), String> {
    println!("session ready: {}", session["sessionId"].as_str().unwrap_or("?"));
    let prepared = core.request(
        "streamer.prepare",
        json!({"session": session}),
        Duration::from_secs(60),
    )?;
    let prepared_session = prepared["context"]["session"]
        .as_object()
        .map(|_| prepared["context"]["session"].clone())
        .unwrap_or_else(|| session.clone());
    let started = core.request(
        "streamer.start",
        json!({"session": prepared_session}),
        Duration::from_secs(60),
    )?;
    println!("streamer started: {started}");
    println!("streaming; press Ctrl+C to stop");
    if let Err(error) = wait_for_interrupt() {
        eprintln!("interrupt setup failed: {error}");
    }
    let _ = core.request("streamer.stop", json!({"reason":"gfn-shore exit"}), Duration::from_secs(10));
    let _ = core.request(
        "session.stop",
        json!({"sessionId": session["sessionId"]}),
        Duration::from_secs(20),
    );
    Ok(())
}

#[cfg(unix)]
fn wait_for_interrupt() -> std::io::Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static INTERRUPTED: AtomicBool = AtomicBool::new(false);
    unsafe extern "C" fn handle(_: libc::c_int) {
        INTERRUPTED.store(true, Ordering::Relaxed);
    }
    unsafe {
        libc::signal(libc::SIGINT, handle as usize);
        libc::signal(libc::SIGTERM, handle as usize);
    }
    while !INTERRUPTED.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

#[cfg(not(unix))]
fn wait_for_interrupt() -> std::io::Result<()> {
    Ok(())
}
