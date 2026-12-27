use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MPV_ENV: &str = "OPENNOW_VIDEO_BACKEND";
const APP_PID_ENV: &str = "OPENNOW_APP_PID";
const CHANNEL_CAPACITY: usize = 8;
const STATS_INTERVAL: Duration = Duration::from_secs(2);
const SHUTDOWN_GRACE: Duration = Duration::from_millis(1500);

#[derive(Debug)]
pub enum MpvPacket {
    AnnexB(Vec<u8>),
    DiscardUntilIdr,
    Quit,
}

pub fn mpv_video_enabled() -> bool {
    std::env::var(MPV_ENV)
        .map(|value| value.trim().eq_ignore_ascii_case("mpv"))
        .unwrap_or(false)
}

fn runtime_file(suffix: &str) -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)?;
    let pid = std::env::var(APP_PID_ENV).unwrap_or_default();
    let name = if pid.chars().all(|c| c.is_ascii_digit()) && !pid.is_empty() {
        format!("opennow-{suffix}-{pid}")
    } else {
        format!("opennow-{suffix}")
    };
    Some(dir.join(name))
}

fn host_window_id() -> Option<String> {
    let mut candidates = Vec::new();
    if let Some(path) = runtime_file("mpv-wid") {
        candidates.push(path);
    }
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        candidates.push(PathBuf::from(dir).join("opennow-mpv-wid"));
    }
    for path in candidates {
        if let Ok(raw) = fs::read_to_string(path) {
            let value = raw.trim();
            if value.parse::<u64>().is_ok() {
                return Some(value.to_owned());
            }
        }
    }
    None
}

pub struct MpvVideoOutput {
    child: Child,
    stdin: Option<ChildStdin>,
    packets: SyncSender<MpvPacket>,
    writer: Option<JoinHandle<()>>,
    stderr: Option<JoinHandle<()>>,
    pub pid: u32,
}

impl MpvVideoOutput {
    pub fn start(width: u32, height: u32) -> Result<Self, String> {
        if !mpv_video_enabled() {
            return Err("external mpv video backend is not enabled".to_owned());
        }
        if std::env::var_os("DISPLAY").is_none() {
            return Err("OPENNOW_VIDEO_BACKEND=mpv requires DISPLAY (QT_QPA_PLATFORM=xcb)".to_owned());
        }
        let program = "/usr/bin/mpv";
        if !PathBuf::from(program).exists() {
            return Err(format!("{program} is not installed"));
        }
        let mut args = vec![
            "-".to_owned(),
            "--no-config".to_owned(),
            "--vo=gpu".to_owned(),
            "--gpu-api=opengl".to_owned(),
            "--gpu-context=x11egl".to_owned(),
            "--fbo-format=rgba8".to_owned(),
            "--hwdec=vaapi".to_owned(),
            "--vaapi-device=/dev/dri/renderD128".to_owned(),
            "--no-audio".to_owned(),
            "--profile=low-latency".to_owned(),
            "--untimed".to_owned(),
            "--no-cache".to_owned(),
            "--cache-pause=no".to_owned(),
            "--demuxer-lavf-format=h264".to_owned(),
            "--demuxer-lavf-o=fflags=nobuffer+discardcorrupt".to_owned(),
            "--framedrop=vo".to_owned(),
            "--input-default-bindings=no".to_owned(),
            "--input-vo-keyboard=no".to_owned(),
            "--input-cursor=no".to_owned(),
            "--no-osc".to_owned(),
            "--no-osd-bar".to_owned(),
            "--keep-open=no".to_owned(),
            "--keepaspect=yes".to_owned(),
            "--force-window=yes".to_owned(),
            "--title=OpenNOW Video".to_owned(),
        ];
        if let Some(wid) = host_window_id() {
            args.push(format!("--wid={wid}"));
        } else {
            args.push(format!("--geometry={width}x{height}"));
        }
        let mut command = Command::new(program);
        command
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if std::env::var_os("LIBVA_DRIVER_NAME").is_none() {
            command.env("LIBVA_DRIVER_NAME", "i965");
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("[mpv-out] failed to spawn {program}: {error}"))?;
        let pid = child.id();
        eprintln!("[mpv-out] started pid={pid} args={}", args.join(" "));
        if let Some(path) = runtime_file("mpv-pid") {
            let _ = fs::write(path, pid.to_string());
        }

        let stderr = child.stderr.take().ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            "[mpv-out] mpv stderr pipe unavailable".to_owned()
        })?;
        let stderr_task = thread::Builder::new()
            .name("opennow-mpv-stderr".to_owned())
            .spawn(move || {
                for line in BufReader::new(stderr).lines() {
                    match line {
                        Ok(line) => {
                            let interesting = line.contains("Using hardware decoding")
                                || line.contains("VO:")
                                || line.contains("vaapi")
                                || line.to_ascii_lowercase().contains("error")
                                || line.to_ascii_lowercase().contains("failed");
                            if interesting {
                                eprintln!("[mpv-out] pid={pid} {line}");
                            }
                        }
                        Err(_) => break,
                    }
                }
            })
            .ok();

        let stdin = child.stdin.take().ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            "[mpv-out] mpv stdin pipe unavailable".to_owned()
        })?;
        let (packets, rx) = sync_channel::<MpvPacket>(CHANNEL_CAPACITY);
        let writer = thread::Builder::new()
            .name("opennow-mpv-writer".to_owned())
            .spawn(move || run_writer(pid, stdin, rx))
            .map_err(|error| {
                let _ = child.kill();
                let _ = child.wait();
                format!("[mpv-out] failed to start writer thread: {error}")
            })?;
        Ok(Self {
            child,
            stdin: None,
            packets,
            writer: Some(writer),
            stderr: stderr_task,
            pid,
        })
    }

    pub fn sender(&self) -> SyncSender<MpvPacket> {
        self.packets.clone()
    }

    pub fn shutdown(&mut self) {
        let _ = self.packets.try_send(MpvPacket::Quit);
        drop(self.stdin.take());
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        let deadline = Instant::now() + SHUTDOWN_GRACE;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
            }
        }
        if let Some(stderr) = self.stderr.take() {
            let _ = stderr.join();
        }
        eprintln!("[mpv-out] stopped pid={}", self.pid);
        if let Some(path) = runtime_file("mpv-pid") {
            let _ = fs::remove_file(path);
        }
    }
}

impl Drop for MpvVideoOutput {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_writer(pid: u32, mut stdin: ChildStdin, rx: Receiver<MpvPacket>) {
    let mut frames = 0_u64;
    let mut bytes = 0_u64;
    let mut started = Instant::now();
    let mut reported = Instant::now();
    let mut broken = false;
    while let Ok(packet) = rx.recv() {
        match packet {
            MpvPacket::Quit => break,
            MpvPacket::DiscardUntilIdr => {
                while let Ok(next) = rx.try_recv() {
                    if matches!(next, MpvPacket::Quit) {
                        return;
                    }
                }
                continue;
            }
            MpvPacket::AnnexB(data) => {
                if broken {
                    continue;
                }
                if let Err(error) = stdin.write_all(&data) {
                    eprintln!("[mpv-out] pid={pid} write failed: {error}");
                    broken = true;
                    break;
                }
                frames += 1;
                bytes += data.len() as u64;
                if reported.elapsed() >= STATS_INTERVAL {
                    let secs = started.elapsed().as_secs_f64().max(0.001);
                    eprintln!(
                        "[mpv-out] pid={pid} frames={frames} fps={:.1} bytes={bytes} ({:.1} KiB/s)",
                        frames as f64 / secs,
                        bytes as f64 / secs / 1024.0
                    );
                    frames = 0;
                    bytes = 0;
                    started = Instant::now();
                    reported = Instant::now();
                }
            }
        }
    }
    drop(stdin);
}

#[derive(Default)]
pub struct ParameterSetCache {
    sps: Vec<Vec<u8>>,
    pps: Vec<Vec<u8>>,
}

impl ParameterSetCache {
    pub fn prepare(&mut self, unit: &[u8], keyframe: bool) -> Option<Vec<u8>> {
        let nalus = split_annex_b(unit);
        if nalus.is_empty() {
            return None;
        }
        let mut sps = Vec::new();
        let mut pps = Vec::new();
        let mut has_idr = false;
        for nalu in &nalus {
            match nalu.first().map(|byte| byte & 0x1f) {
                Some(7) => sps.push(nalu.clone()),
                Some(8) => pps.push(nalu.clone()),
                Some(5) => has_idr = true,
                _ => {}
            }
        }
        if !keyframe {
            return Some(join_annex_b(nalus));
        }
        let mut changed = false;
        if !sps.is_empty() && sps != self.sps {
            self.sps = sps.clone();
            changed = true;
        }
        if !pps.is_empty() && pps != self.pps {
            self.pps = pps.clone();
            changed = true;
        }
        if self.sps.is_empty() || self.pps.is_empty() || !has_idr {
            return None;
        }
        if changed {
            eprintln!("[mpv-out] H.264 SPS/PPS updated before IDR");
        }
        let mut out = Vec::with_capacity(unit.len() + 64);
        if sps.is_empty() || changed {
            for nalu in &self.sps {
                push_annex_b(&mut out, nalu);
            }
            for nalu in &self.pps {
                push_annex_b(&mut out, nalu);
            }
        }
        for nalu in &nalus {
            push_annex_b(&mut out, nalu);
        }
        Some(out)
    }
}

fn split_annex_b(unit: &[u8]) -> Vec<Vec<u8>> {
    let mut nalus = Vec::new();
    let mut start = None;
    let mut index = 0;
    while index + 2 < unit.len() {
        if unit[index] == 0 && unit[index + 1] == 0 && unit[index + 2] == 1 {
            if let Some(begin) = start {
                let mut end = index;
                while end > begin && unit[end - 1] == 0 {
                    end -= 1;
                }
                if end > begin {
                    nalus.push(unit[begin..end].to_vec());
                }
            }
            index += 3;
            start = Some(index);
        } else {
            index += 1;
        }
    }
    if let Some(begin) = start {
        let mut end = unit.len();
        while end > begin && unit[end - 1] == 0 {
            end -= 1;
        }
        if end > begin {
            nalus.push(unit[begin..end].to_vec());
        }
    }
    nalus
}

fn push_annex_b(out: &mut Vec<u8>, nalu: &[u8]) {
    out.extend_from_slice(&[0, 0, 0, 1]);
    out.extend_from_slice(nalu);
}

fn join_annex_b(nalus: Vec<Vec<u8>>) -> Vec<u8> {
    let total = nalus.iter().map(|nalu| nalu.len() + 4).sum();
    let mut out = Vec::with_capacity(total);
    for nalu in nalus {
        push_annex_b(&mut out, &nalu);
    }
    out
}

pub fn log_channel_full() {
    eprintln!("[mpv-out] stdin queue full; discarding until next IDR");
}
