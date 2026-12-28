use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::media::{DecodeTimingsReport, MediaFeedback};

const MPV_ENV: &str = "OPENNOW_VIDEO_BACKEND";
const APP_PID_ENV: &str = "OPENNOW_APP_PID";
const CHANNEL_CAPACITY: usize = 8;
const MAX_PENDING_BYTES: usize = 64 * 1024;
const STATS_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum MpvPacket {
    AnnexB { data: Vec<u8>, keyframe: bool },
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

fn remove_pid_files() {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let _ = fs::remove_file(PathBuf::from(dir).join("opennow-mpv-pid"));
    }
    if let Some(path) = runtime_file("mpv-pid") {
        let _ = fs::remove_file(path);
    }
}

fn remove_runtime_files() {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let dir = PathBuf::from(dir);
        let _ = fs::remove_file(dir.join("opennow-mpv-wid"));
        let _ = fs::remove_file(dir.join("opennow-mpv-pid"));
    }
    for suffix in ["mpv-wid", "mpv-pid"] {
        if let Some(path) = runtime_file(suffix) {
            let _ = fs::remove_file(path);
        }
    }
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
    packets: Option<SyncSender<MpvPacket>>,
    writer_done: Receiver<()>,
    stderr_done: Receiver<()>,
    pub backpressure: Arc<AtomicBool>,
    pub pid: u32,
}

impl MpvVideoOutput {
    pub fn start(
        width: u32,
        height: u32,
        feedback: Sender<MediaFeedback>,
    ) -> Result<Self, String> {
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
        let wayland_input = std::env::var("OPENNOW_INPUT_BACKEND")
            .map(|value| value.trim().eq_ignore_ascii_case("wayland"))
            .unwrap_or(false);
        let streamer_owned_input = std::env::var("OPENNOW_MPV_INPUT_OWNER").as_deref()
            == Ok("streamer")
            || wayland_input;
        if wayland_input || streamer_owned_input {
            remove_runtime_files();
        } else {
            remove_pid_files();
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
            "--demuxer-lavf-buffersize=4096".to_owned(),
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
        if wayland_input {
            args.push("--fullscreen".to_owned());
        } else if !streamer_owned_input {
            if let Some(wid) = host_window_id() {
                args.push(format!("--wid={wid}"));
            } else {
                args.push(format!("--geometry={width}x{height}"));
            }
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
        let generic_pid = std::env::var_os("XDG_RUNTIME_DIR")
            .map(|dir| PathBuf::from(dir).join("opennow-mpv-pid"));
        if let Some(path) = generic_pid {
            let _ = fs::write(path, pid.to_string());
        }

        let stderr = child.stderr.take().ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            "[mpv-out] mpv stderr pipe unavailable".to_owned()
        })?;
        let (stderr_tx, stderr_done) = std::sync::mpsc::channel();
        thread::Builder::new()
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
                let _ = stderr_tx.send(());
            })
            .map_err(|error| {
                let _ = child.kill();
                let _ = child.wait();
                format!("[mpv-out] failed to start stderr reader: {error}")
            })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            "[mpv-out] mpv stdin pipe unavailable".to_owned()
        })?;
        let (packets, rx) = sync_channel::<MpvPacket>(CHANNEL_CAPACITY);
        let (writer_tx, writer_done) = std::sync::mpsc::channel();
        let backpressure = Arc::new(AtomicBool::new(false));
        let writer_backpressure = Arc::clone(&backpressure);
        thread::Builder::new()
            .name("opennow-mpv-writer".to_owned())
            .spawn(move || {
                run_writer(pid, stdin, rx, writer_backpressure, feedback);
                let _ = writer_tx.send(());
            })
            .map_err(|error| {
                let _ = child.kill();
                let _ = child.wait();
                format!("[mpv-out] failed to start writer thread: {error}")
            })?;
        Ok(Self {
            child,
            packets: Some(packets),
            writer_done,
            stderr_done,
            backpressure,
            pid,
        })
    }

    pub fn sender(&self) -> SyncSender<MpvPacket> {
        self.packets
            .as_ref()
            .expect("mpv output sender")
            .clone()
    }

    pub fn shutdown(&mut self) {
        self.packets.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = self.writer_done.recv_timeout(Duration::from_secs(2));
        let _ = self.stderr_done.recv_timeout(Duration::from_secs(1));
        remove_runtime_files();
        eprintln!("[mpv-out] stopped pid={}", self.pid);
    }
}

impl Drop for MpvVideoOutput {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_writer(
    pid: u32,
    mut stdin: std::process::ChildStdin,
    rx: Receiver<MpvPacket>,
    backpressure: Arc<AtomicBool>,
    feedback: Sender<MediaFeedback>,
) {
    unsafe {
        let fd = stdin.as_raw_fd();
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
    let mut pending: VecDeque<Vec<u8>> = VecDeque::new();
    let mut pending_bytes = 0_usize;
    let mut discard_active = false;
    let mut playback_started = false;
    let mut frames = 0_u64;
    let mut bytes = 0_u64;
    let epoch_started = Instant::now();
    let mut window_started = Instant::now();
    let mut reported = Instant::now();
    loop {
        let timeout = if pending_bytes >= MAX_PENDING_BYTES {
            Duration::from_millis(0)
        } else {
            Duration::from_millis(20)
        };
        match rx.recv_timeout(timeout) {
            Ok(MpvPacket::Quit) => break,
            Ok(MpvPacket::DiscardUntilIdr) => {
                discard_active = true;
                pending.clear();
                pending_bytes = 0;
                backpressure.store(false, Ordering::Release);
                continue;
            }
            Ok(MpvPacket::AnnexB { data, keyframe }) => {
                if discard_active {
                    if !keyframe {
                        continue;
                    }
                    discard_active = false;
                }
                if pending_bytes + data.len() > MAX_PENDING_BYTES {
                    if !keyframe {
                        backpressure.store(true, Ordering::Release);
                        continue;
                    }
                    pending.clear();
                    pending_bytes = 0;
                }
                pending_bytes += data.len();
                pending.push_back(data);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        while let Some(front) = pending.front_mut() {
            match stdin.write(front) {
                Ok(0) => {
                    eprintln!("[mpv-out] pid={pid} stdin closed");
                    drop(stdin);
                    return;
                }
                Ok(n) => {
                    front.drain(..n);
                    pending_bytes -= n;
                    bytes += n as u64;
                    if front.is_empty() {
                        pending.pop_front();
                        frames += 1;
                    }
                    if !playback_started {
                        playback_started = true;
                        let _ = feedback.send(MediaFeedback::PlaybackStarted {
                            backend: "External mpv VA-API",
                        });
                        eprintln!("[mpv-out] pid={pid} first Annex-B frame written");
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) => {
                    eprintln!("[mpv-out] pid={pid} write failed: {error}");
                    drop(stdin);
                    return;
                }
            }
        }
        backpressure.store(pending_bytes >= MAX_PENDING_BYTES / 3, Ordering::Release);
        if reported.elapsed() >= STATS_INTERVAL {
            let secs = window_started.elapsed().as_secs_f64().max(0.001);
            eprintln!(
                "[mpv-out] pid={pid} frames={frames} fps={:.1} bytes={bytes} pending={} KiB ({:.1} KiB/s)",
                frames as f64 / secs,
                pending_bytes / 1024,
                bytes as f64 / secs / 1024.0
            );
            let now = Instant::now();
            let _ = feedback.send(MediaFeedback::DecodeTimings(DecodeTimingsReport {
                call: None,
                residence: None,
                call_window_samples: 0,
                residence_window_samples: 0,
                submissions_total: frames,
                outputs_total: frames,
                output_calls_total: frames,
                last_submission_at: Some(now),
                last_output_at: Some(now),
                in_flight: pending.len(),
                oldest_in_flight_at: None,
                epoch: 1,
                epoch_started_at: Some(epoch_started),
                unmatched_outputs: 0,
                unmatched_submissions: 0,
            }));
            frames = 0;
            bytes = 0;
            window_started = now;
            reported = now;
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
