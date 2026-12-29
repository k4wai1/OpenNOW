use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::time::{Duration, Instant};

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

fn region_name(url: &str) -> String {
    url.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(url)
        .to_owned()
}

pub fn list(core: &mut CoreClient) -> Result<Vec<RegionInfo>, String> {
    if let Ok(value) = core.request(
        "network.regions.list",
        json!({}),
        Duration::from_secs(45),
    ) {
        let provider = value["providerIdpId"].as_str().unwrap_or_default().to_owned();
        let mut result = Vec::new();
        if let Some(regions) = value["regions"].as_array() {
            for entry in regions {
                if let (Some(name), Some(url)) = (entry["name"].as_str(), entry["url"].as_str()) {
                    result.push(RegionInfo {
                        name: name.to_owned(),
                        url: url.to_owned(),
                        provider_idp_id: provider.clone(),
                    });
                }
            }
        }
        if !result.is_empty() {
            return Ok(result);
        }
    }
    let settings = core.request("settings.get", json!({}), Duration::from_secs(45))?;
    let settings = &settings["settings"];
    let provider = settings["regionProviderIdpId"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let mut result = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(current) = settings["region"].as_str() {
        if !current.is_empty() && seen.insert(current.to_owned()) {
            result.push(RegionInfo {
                name: region_name(current),
                url: current.to_owned(),
                provider_idp_id: provider.clone(),
            });
        }
    }
    if let Some(map) = settings["providerRegions"].as_object() {
        for (idp_id, urls) in map {
            for (key, value) in urls.as_object().into_iter().flatten() {
                if let Some(url) = value.as_str() {
                    if !url.is_empty() && seen.insert(url.to_owned()) {
                        let name = if key == "region" || key == "url" {
                            region_name(url)
                        } else {
                            key.clone()
                        };
                        result.push(RegionInfo {
                            name,
                            url: url.to_owned(),
                            provider_idp_id: idp_id.clone(),
                        });
                    }
                }
            }
        }
    }
    if result.is_empty() {
        return Err("no GFN regions available (provider discovery unreachable)".to_owned());
    }
    Ok(result)
}

fn tcp_rtt(url: &str) -> Option<f64> {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or(url);
    let address = format!("{host}:443");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = address.to_socket_addrs().and_then(|mut addrs| {
            let addr = addrs.next().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "no address")
            })?;
            let started = Instant::now();
            let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
            drop(stream);
            Ok(started.elapsed().as_secs_f64() * 1000.0)
        });
        let _ = tx.send(result.ok());
    });
    rx.recv_timeout(Duration::from_secs(4)).ok().flatten()
}

pub fn measure(
    _core: &mut CoreClient,
    regions: &[RegionInfo],
    sample_count: usize,
) -> Result<Vec<RegionScore>, String> {
    let mut samples: Vec<Vec<f64>> = vec![Vec::new(); regions.len()];
    for _ in 0..sample_count.max(1) {
        for (index, region) in regions.iter().enumerate() {
            if let Some(rtt) = tcp_rtt(&region.url) {
                samples[index].push(rtt);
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
