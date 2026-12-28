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
    let result = core.request(
        "catalog.public.list",
        json!({"searchQuery": query, "limit": 100}),
        Duration::from_secs(60),
    )?;
    let games = result["games"].as_array().ok_or("catalog returned no games")?;
    let lower = query.to_lowercase();
    let mut matches = Vec::new();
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
    Ok(matches)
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
