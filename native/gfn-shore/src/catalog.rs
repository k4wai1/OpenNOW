use std::time::Duration;

use serde_json::{Value, json};

use crate::core_rpc::CoreClient;

#[derive(Debug, Clone)]
pub struct GameMatch {
    pub title: String,
    pub app_id: String,
}

#[derive(Debug, Clone)]
pub struct LaunchChoice {
    pub title: String,
    pub app_id: String,
    pub variant_id: String,
    pub scope: Value,
    pub inspection: Value,
}

fn id_string(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return Some(text.to_owned());
    }
    value.as_i64().map(|number| number.to_string())
}

pub fn search(core: &mut CoreClient, query: &str) -> Result<Vec<GameMatch>, String> {
    let lower = query.to_lowercase();
    let result = core.request(
        "catalog.public.list",
        json!({"searchQuery": query, "limit": 100}),
        Duration::from_secs(20),
    );
    let mut matches = Vec::new();
    if let Ok(result) = result {
        if let Some(games) = result["games"].as_array() {
            for game in games {
                let Some(title) = game["title"].as_str() else {
                    continue;
                };
                let Some(app_id) = id_string(&game["id"]) else {
                    continue;
                };
                if title.to_lowercase().contains(&lower) {
                    matches.push(GameMatch {
                        title: title.to_owned(),
                        app_id,
                    });
                }
            }
        }
    }
    if !matches.is_empty() {
        return Ok(matches);
    }
    let cache_dir = std::path::PathBuf::from(
        std::env::var("HOME").unwrap_or_default(),
    )
    .join(".config/OpenNOW/store-cache-v2");
    if let Ok(entries) = std::fs::read_dir(cache_dir) {
        for entry in entries.flatten() {
            let Ok(bytes) = std::fs::read(entry.path()) else {
                continue;
            };
            let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            collect_cached_games(&value, &lower, &mut matches);
        }
    }
    matches.sort_by(|a, b| a.title.cmp(&b.title));
    matches.dedup_by(|a, b| a.app_id == b.app_id);
    Ok(matches)
}

fn collect_cached_games(value: &Value, query: &str, out: &mut Vec<GameMatch>) {
    match value {
        Value::Object(map) => {
            if let (Some(title), Some(id)) = (map.get("title").and_then(Value::as_str), map.get("id").and_then(id_string)) {
                if title.to_lowercase().contains(query) {
                    out.push(GameMatch {
                        title: title.to_owned(),
                        app_id: id,
                    });
                }
            }
            for child in map.values() {
                collect_cached_games(child, query, out);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_cached_games(child, query, out);
            }
        }
        _ => {}
    }
}

pub fn inspect(core: &mut CoreClient, query: &str) -> Result<LaunchChoice, String> {
    let matches = search(core, query)?;
    let exact = matches
        .iter()
        .find(|item| item.title.eq_ignore_ascii_case(query))
        .or_else(|| matches.first())
        .ok_or_else(|| format!("game '{query}' not found in catalog"))?;
    let detail = core.request(
        "catalog.game.get",
        json!({"appId": exact.app_id}),
        Duration::from_secs(60),
    )?;
    let variants = detail["game"]["variants"]
        .as_array()
        .ok_or("catalog game has no launch variants")?;
    let variant = variants
        .iter()
        .find(|variant| variant["inLibrary"].as_bool() == Some(true))
        .or_else(|| variants.first())
        .ok_or("no variant available for this game")?;
    let variant_id = id_string(&variant["id"]).ok_or("variant has no id")?;
    let inspection = core.request(
        "catalog.launch.inspect",
        json!({"appId": exact.app_id, "variantId": variant_id}),
        Duration::from_secs(60),
    )?;
    if inspection["decision"]["status"] != "ready" {
        return Err(inspection["decision"]["message"]
            .as_str()
            .unwrap_or("game is not ready to launch")
            .to_owned());
    }
    Ok(LaunchChoice {
        title: exact.title.clone(),
        app_id: exact.app_id.clone(),
        variant_id,
        scope: inspection["scope"].clone(),
        inspection,
    })
}
