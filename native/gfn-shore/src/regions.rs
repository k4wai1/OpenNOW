use std::time::Duration;

use serde_json::{Value, json};

use crate::core_rpc::CoreClient;

#[derive(Debug, Clone)]
pub struct RegionInfo {
    pub name: String,
    pub url: String,
    pub provider_idp_id: String,
}

#[derive(Debug, Clone)]
pub struct RegionScore {
    pub name: String,
    pub url: String,
    pub provider_idp_id: String,
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    pub score: f64,
    pub samples: usize,
}

pub fn list(core: &mut CoreClient) -> Result<Vec<RegionInfo>, String> {
    let value = core.request("network.regions.list", json!({}), Duration::from_secs(30))?;
    let provider = value["providerIdpId"].as_str().unwrap_or_default().to_owned();
    let regions = value["regions"]
        .as_array()
        .ok_or("network.regions.list returned no regions")?;
    let mut result = Vec::new();
    for entry in regions {
        let Some(name) = entry["name"].as_str() else {
            continue;
        };
        let Some(url) = entry["url"].as_str() else {
            continue;
        };
        result.push(RegionInfo {
            name: name.to_owned(),
            url: url.to_owned(),
            provider_idp_id: provider.clone(),
        });
    }
    if result.is_empty() {
        return Err("no GFN regions available".to_owned());
    }
    Ok(result)
}

pub fn measure(
    core: &mut CoreClient,
    regions: &[RegionInfo],
    sample_count: usize,
) -> Result<Vec<RegionScore>, String> {
    let mut samples: Vec<Vec<f64>> = vec![Vec::new(); regions.len()];
    let payload: Vec<Value> = regions
        .iter()
        .map(|region| json!({"name": region.name, "url": region.url}))
        .collect();
    for _ in 0..sample_count.max(1) {
        let result = core.request(
            "network.regions.ping",
            json!({"regions": payload}),
            Duration::from_secs(30),
        )?;
        let entries = result["results"].as_array().ok_or("invalid ping results")?;
        for (index, entry) in entries.iter().enumerate().take(regions.len()) {
            if let Some(ping) = entry["pingMs"].as_f64().filter(|value| value.is_finite() && *value > 0.0) {
                samples[index].push(ping);
            }
        }
    }
    Ok(regions
        .iter()
        .zip(samples.iter())
        .map(|(region, values)| {
            let mut sorted = values.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let percentile = |p: f64| -> Option<f64> {
                if sorted.is_empty() {
                    return None;
                }
                let index = ((sorted.len() - 1) as f64 * p).round() as usize;
                sorted.get(index).copied()
            };
            let p50 = percentile(0.5);
            let p95 = percentile(0.95);
            let jitter = p50.map(|median| {
                values.iter().map(|v| (v - median).abs()).sum::<f64>() / values.len() as f64
            });
            let score = match (p50, p95, jitter) {
                (Some(p50), Some(p95), Some(jitter)) => p50 + 1.5 * jitter + 0.05 * p95,
                _ => f64::INFINITY,
            };
            RegionScore {
                name: region.name.clone(),
                url: region.url.clone(),
                provider_idp_id: region.provider_idp_id.clone(),
                p50_ms: p50,
                p95_ms: p95,
                jitter_ms: jitter,
                score,
                samples: values.len(),
            }
        })
        .collect())
}

pub fn apply_region(core: &mut CoreClient, region: &RegionScore) -> Result<(), String> {
    core.request(
        "settings.set",
        json!({"key":"region", "value":region.url, "providerIdpId":region.provider_idp_id}),
        Duration::from_secs(15),
    )?;
    Ok(())
}

pub fn print_rankings(scores: &[RegionScore]) {
    let mut ranked: Vec<&RegionScore> = scores.iter().collect();
    ranked.sort_by(|a, b| a.score.total_cmp(&b.score));
    println!("region\tp50_ms\tp95_ms\tjitter_ms\tscore\tsamples");
    for item in ranked {
        let fmt = |value: Option<f64>| match value {
            Some(v) => format!("{v:.1}"),
            None => "-".to_owned(),
        };
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}",
            item.name,
            fmt(item.p50_ms),
            fmt(item.p95_ms),
            fmt(item.jitter_ms),
            if item.score.is_finite() {
                format!("{:.1}", item.score)
            } else {
                "unreachable".to_owned()
            },
            item.samples
        );
    }
}
