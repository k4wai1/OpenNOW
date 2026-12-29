use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub struct CoreClient {
    child: Child,
    stdin: ChildStdin,
    next_id: AtomicU64,
    messages: Arc<Mutex<Vec<Value>>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl CoreClient {
    pub fn spawn(core_bin: &str) -> Result<Self, String> {
        if !std::path::Path::new(core_bin).is_file() {
            return Err(format!("opennow-core not found at {core_bin}"));
        }
        let mut child = Command::new(core_bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| format!("failed to spawn {core_bin}: {error}"))?;
        let stdin = child.stdin.take().ok_or("core stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("core stdout unavailable")?;
        let messages = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&messages);
        let reader = std::thread::Builder::new()
            .name("gfn-shore-core-reader".to_owned())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    match line {
                        Ok(line) if !line.trim().is_empty() => {
                            eprintln!("[gfn-shore] core line: {}", &line[..line.len().min(120)]);
                            if let Ok(value) = serde_json::from_str::<Value>(&line) {
                                if let Ok(mut list) = sink.lock() {
                                    list.push(value);
                                    if list.len() > 512 {
                                        let keep = list.len().saturating_sub(256);
                                    list.drain(..keep);
                                    }
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            child,
            stdin,
            next_id: AtomicU64::new(1),
            messages,
            reader: Some(reader),
        })
    }

    pub fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = format!("gfn-shore-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let message = json!({"type":"request", "id":id, "method":method, "params":params});
        serde_json::to_writer(&mut self.stdin, &message)
            .map_err(|error| format!("core write failed: {error}"))?;
        self.stdin
            .write_all(b"\n")
            .and_then(|_| self.stdin.flush())
            .map_err(|error| format!("core flush failed: {error}"))?;
        eprintln!("[gfn-shore] sent {method} id={id}");
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(mut list) = self.messages.lock() {
                if let Some(pos) = list.iter().position(|entry| {
                    entry["type"] == "response" && entry["id"] == id
                }) {
                    let response = list.remove(pos);
                    if response["ok"] == true {
                        let _ = serde_json::to_writer(
                            &mut self.stdin,
                            &json!({"type":"ack", "id":id}),
                        );
                        let _ = self.stdin.write_all(b"\n");
                        let _ = self.stdin.flush();
                        Ok(response["result"].clone())
                    } else {
                        Err(response["error"]["message"]
                            .as_str()
                            .unwrap_or("core request failed")
                            .to_owned())
                    };
                }
            }
            if Instant::now() >= deadline {
                return Err(format!("core request {method} timed out"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn events(&self) -> Vec<Value> {
        self.messages
            .lock()
            .map(|list| {
                list.iter()
                    .filter(|entry| entry["type"] == "event")
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl Drop for CoreClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}
