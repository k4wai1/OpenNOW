mod catalog;
mod core_rpc;
mod launch;
mod regions;

use std::env;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;

use crate::core_rpc::CoreClient;

fn usage() {
    eprintln!(
        "usage: gfn-shore [--core PATH] [--input-surface layer|toplevel] <auth|regions|catalog|play|status|stop> [options]\n\
         options:\n\
           regions [--samples N] [--auto]\n\
           catalog [--query TITLE]\n\
           play [--region NAME|auto] [--game TITLE] [--samples N]\n"
    );
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|item| item == flag)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|item| item == flag)
}

fn default_core() -> PathBuf {
    if let Ok(path) = env::var("GFN_SHORE_CORE") {
        return PathBuf::from(path);
    }
    let sibling = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("opennow-core")));
    if let Some(path) = sibling {
        if path.is_file() {
            return path;
        }
    }
    PathBuf::from(format!(
        "{}/.local/share/gfn-shore-void-musl-x86_64/bin/opennow-core",
        env::var("HOME").unwrap_or_default()
    ))
}

fn setup_env() {
    env::set_var("OPENNOW_VIDEO_BACKEND", "mpv");
    env::set_var("OPENNOW_INPUT_BACKEND", "wayland");
    env::set_var("OPENNOW_MPV_INPUT_OWNER", "wayland");
    if env::var_os("LIBVA_DRIVER_NAME").is_none() {
        env::set_var("LIBVA_DRIVER_NAME", "i965");
    }
    if env::var_os("WAYLAND_DISPLAY").is_none() {
        env::set_var("WAYLAND_DISPLAY", "wayland-0");
    }
    if env::var_os("DISPLAY").is_none() {
        env::set_var("DISPLAY", ":0");
    }
    if env::var_os("XDG_RUNTIME_DIR").is_none() {
        env::set_var("XDG_RUNTIME_DIR", format!("/run/user/{}", unsafe { libc::getuid() }));
    }
    env::set_var("OPENNOW_APP_PID", std::process::id().to_string());
}

fn main() {
    let mut args: Vec<String> = env::args().skip(1).collect();
    if let Some(index) = args
        .iter()
        .position(|item| item.starts_with("--input-surface=") || item == "--input-surface")
    {
        let value = if let Some(inline) = args[index].strip_prefix("--input-surface=") {
            inline.to_owned()
        } else {
            args.get(index + 1).cloned().unwrap_or_default()
        };
        args.remove(index);
        if args.get(index).is_some_and(|item| item == "--input-surface") {
            args.remove(index);
        }
        if !matches!(value.as_str(), "layer" | "toplevel") {
            eprintln!("--input-surface must be layer or toplevel");
            std::process::exit(2);
        }
        env::set_var("OPENNOW_INPUT_SURFACE", value);
    }
    let core_bin = if let Some(pos) = args.iter().position(|item| item == "--core") {
        if pos + 1 >= args.len() {
            usage();
            std::process::exit(2);
        }
        args.remove(pos + 1);
        args.remove(pos)
    } else {
        default_core().to_string_lossy().into_owned()
    };
    let command = match args.first() {
        Some(command) => {
            let command = command.clone();
            args.remove(0);
            command
        }
        None => {
            usage();
            std::process::exit(2);
        }
    };
    setup_env();
    let mut core = match CoreClient::spawn(&core_bin) {
        Ok(core) => core,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = core.request(
        "core.hello",
        json!({"protocolVersion": 6}),
        Duration::from_secs(180),
    ) {
        eprintln!("core startup failed: {error}");
        std::process::exit(1);
    }
    let result = match command.as_str() {
        "auth" => cmd_auth(&mut core),
        "regions" => cmd_regions(&mut core, &args),
        "catalog" => cmd_catalog(&mut core, &args),
        "play" => cmd_play(&mut core, &args),
        "status" => core
            .request("streamer.status.get", json!({}), Duration::from_secs(15))
            .map(|status| println!("{status}")),
        "stop" => core
            .request("streamer.stop", json!({"reason":"gfn-shore stop"}), Duration::from_secs(15))
            .map(|status| println!("{status}")),
        _ => {
            usage();
            std::process::exit(2);
        }
    };
    if let Err(error) = result {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn cmd_auth(core: &mut CoreClient) -> Result<(), String> {
    let hello = core.request("core.hello", json!({"protocolVersion": 6}), Duration::from_secs(60))?;
    let settings = core.request("settings.get", json!({}), Duration::from_secs(45))?;
    let regions = regions::list(core)?;
    println!(
        "ok=true core={} region={} regions={}",
        hello["coreVersion"].as_str().unwrap_or("?"),
        settings["settings"]["region"].as_str().unwrap_or("?"),
        regions.len()
    );
    Ok(())
}

fn resolve_regions(
    core: &mut CoreClient,
    samples: usize,
) -> Result<Vec<regions::RegionScore>, String> {
    let list = regions::list(core)?;
    let scores = regions::measure(core, &list, samples)?;
    regions::print_rankings(&scores);
    Ok(scores)
}

fn best_region(scores: &[regions::RegionScore]) -> Option<&regions::RegionScore> {
    scores
        .iter()
        .filter(|score| score.score.is_finite())
        .min_by(|a, b| a.score.total_cmp(&b.score))
}

fn cmd_regions(core: &mut CoreClient, args: &[String]) -> Result<(), String> {
    let samples = arg_value(args, "--samples")
        .and_then(|value| value.parse().ok())
        .unwrap_or(3);
    let scores = resolve_regions(core, samples)?;
    if has_flag(args, "--auto") {
        let best = best_region(&scores).ok_or("no reachable GFN region")?;
        regions::apply_region(core, best)?;
        println!("selected={} url={} score={:.1}", best.name, best.url, best.score);
    }
    Ok(())
}

fn cmd_catalog(core: &mut CoreClient, args: &[String]) -> Result<(), String> {
    let query = arg_value(args, "--query").unwrap_or_else(|| "Wuthering Waves".to_owned());
    let matches = catalog::search(core, &query)?;
    for item in matches {
        println!("{}\t{}", item.title, item.app_id);
    }
    Ok(())
}

fn cmd_play(core: &mut CoreClient, args: &[String]) -> Result<(), String> {
    let game = arg_value(args, "--game").unwrap_or_else(|| "Wuthering Waves".to_owned());
    let region_choice = arg_value(args, "--region").unwrap_or_else(|| "auto".to_owned());
    let samples = arg_value(args, "--samples")
        .and_then(|value| value.parse().ok())
        .unwrap_or(3);
    let scores = resolve_regions(core, samples)?;
    let selected = if region_choice.eq_ignore_ascii_case("auto") {
        let best = best_region(&scores).ok_or("no reachable GFN region")?;
        regions::apply_region(core, best)?;
        best.clone()
    } else {
        scores
            .iter()
            .find(|item| item.name.eq_ignore_ascii_case(&region_choice))
            .cloned()
            .ok_or_else(|| format!("unknown region '{region_choice}'"))?
    };
    println!("launching {game} in {} (score={:.1})", selected.name, selected.score);
    let choice = catalog::inspect(core, &game)?;
    launch::play(core, &choice, &selected.name)
}
