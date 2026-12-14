//! A Sail server: the remote-control protocol built into Ship of Harkinian.
//!
//! SoH connects to us as a TCP client (its `gRemote.Sail` settings) and keeps
//! retrying until we listen. Messages both ways are JSON objects, each followed by
//! a 0 byte (soh/Network/Network.cpp).
//!
//! We send:
//!   {"id", "type": "command", "command": "<console command>"}
//!   {"id", "type": "effect", "effect": {"type": "apply", "name": "SetFlag", "parameters": [..]}}
//! SoH answers each with {"id", "type": "result", "status": "success" | "failure" | "try_again"}.
//! It also sends {"type": "hook", "hook": {"type": "OnFlagSet", ...}} as the game runs
//! (soh/Network/Sail/Sail.cpp, RegisterHooks).
//!
//! SoH handles our messages on its network thread, so a console command runs
//! whatever the game is doing: only send commands that are safe at that moment.

use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const DEFAULT_PORT: u16 = 43384;

/// What SoH tells us, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Hook {
    Connected,
    Disconnected,
    LoadGame { file: i64 },
    ExitGame { file: i64 },
    TransitionEnd { scene: i64 },
    ItemReceive { table: i64, item: i64 },
    FlagSet { kind: i64, flag: i64 },
    SceneFlagSet { scene: i64, kind: i64, flag: i64 },
    /// Metro build: Link took an entrance the app marked as a door into another game.
    MetroDoor { entrance: i64 },
    /// Metro build, answer to `metro_status`: what's loaded right now.
    MetroStatus { loaded: bool, file: i64, seed: String, counter: i64, scene: i64, entrance: i64 },
    /// Metro build, answer to `metro_save`: whether it saved.
    MetroSaved { ok: bool },
    /// Metro build: Link took an entrance that isn't a door into another game; `target` is
    /// where SoH's entrance shuffle sends him.
    MetroEntrance { entrance: i64, target: i64 },
    /// Metro build: Link arrived in a scene, through `entrance` (after SoH's overrides).
    MetroArrived { scene: i64, entrance: i64 },
}

impl Hook {
    fn from_json(v: &Value) -> Option<Hook> {
        let h = &v["hook"];
        let n = |k: &str| h[k].as_i64().unwrap_or(-1);
        Some(match h["type"].as_str()? {
            "OnLoadGame" => Hook::LoadGame { file: n("fileNum") },
            "OnExitGame" => Hook::ExitGame { file: n("fileNum") },
            "OnTransitionEnd" => Hook::TransitionEnd { scene: n("sceneNum") },
            "OnItemReceive" => Hook::ItemReceive { table: n("tableId"), item: n("getItemId") },
            "OnFlagSet" => Hook::FlagSet { kind: n("flagType"), flag: n("flag") },
            "OnSceneFlagSet" => Hook::SceneFlagSet { scene: n("sceneNum"), kind: n("flagType"), flag: n("flag") },
            "MetroDoor" => Hook::MetroDoor { entrance: n("entrance") },
            "MetroStatus" => Hook::MetroStatus {
                loaded: h["loaded"].as_bool().unwrap_or(false),
                file: n("fileNum"),
                seed: h["seed"].as_str().unwrap_or("").to_string(),
                counter: n("counter"),
                scene: n("sceneNum"),
                entrance: n("entrance"),
            },
            "MetroEntrance" => Hook::MetroEntrance { entrance: n("entrance"), target: n("target") },
            "MetroArrived" => Hook::MetroArrived { scene: n("sceneNum"), entrance: n("entrance") },
            "MetroSaved" => Hook::MetroSaved { ok: h["ok"].as_bool().unwrap_or(false) },
            _ => return None,
        })
    }
}

#[derive(Default)]
struct State {
    stream: Option<TcpStream>,
    hooks: VecDeque<Hook>,
    /// Message id -> SoH's answer.
    results: HashMap<u64, String>,
}

/// The listening server. One SoH at a time; a new connection replaces the old one.
pub struct Sail {
    state: Mutex<State>,
    connected: AtomicBool,
    next_id: AtomicU64,
    stop: AtomicBool,
    pub port: u16,
}

impl Sail {
    /// Listen on 127.0.0.1:`port` (in a background thread).
    pub fn start(port: u16) -> Result<Arc<Sail>, String> {
        // The previous session's server may take a moment to let go of the port.
        let mut tries = 0;
        let listener = loop {
            match TcpListener::bind(("127.0.0.1", port)) {
                Ok(l) => break l,
                Err(_) if tries < 15 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => return Err(format!("can't listen for Ship of Harkinian on port {port}: {e}")),
            }
        };
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
        let sail = Arc::new(Sail {
            state: Mutex::new(State::default()),
            connected: AtomicBool::new(false),
            next_id: AtomicU64::new(1),
            stop: AtomicBool::new(false),
            port,
        });
        let s = sail.clone();
        std::thread::Builder::new()
            .name("sail".into())
            .spawn(move || s.accept_loop(listener))
            .map_err(|e| e.to_string())?;
        Ok(sail)
    }

    fn accept_loop(self: Arc<Self>, listener: TcpListener) {
        while !self.stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nodelay(true);
                    let _ = stream.set_nonblocking(false);
                    let Ok(reader) = stream.try_clone() else { continue };
                    {
                        let mut st = self.state.lock().unwrap();
                        if let Some(old) = st.stream.take() {
                            let _ = old.shutdown(std::net::Shutdown::Both);
                        }
                        st.stream = Some(stream);
                        st.hooks.push_back(Hook::Connected);
                    }
                    self.connected.store(true, Ordering::Relaxed);
                    let s = self.clone();
                    let _ = std::thread::Builder::new().name("sail-read".into()).spawn(move || s.read_loop(reader));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
                Err(_) => std::thread::sleep(Duration::from_millis(500)),
            }
        }
    }

    fn read_loop(self: Arc<Self>, mut stream: TcpStream) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    while let Some(end) = buf.iter().position(|&b| b == 0) {
                        let packet: Vec<u8> = buf.drain(..=end).collect();
                        if let Ok(v) = serde_json::from_slice::<Value>(&packet[..packet.len() - 1]) {
                            self.incoming(v);
                        }
                    }
                }
            }
        }
        // Only report a disconnect if this was still the current connection.
        let mut st = self.state.lock().unwrap();
        let current = st
            .stream
            .as_ref()
            .and_then(|s| s.peer_addr().ok())
            .zip(stream.peer_addr().ok())
            .is_some_and(|(a, b)| a == b);
        if current || st.stream.is_none() {
            st.stream = None;
            st.hooks.push_back(Hook::Disconnected);
            self.connected.store(false, Ordering::Relaxed);
        }
    }

    fn incoming(&self, v: Value) {
        let mut st = self.state.lock().unwrap();
        match v["type"].as_str() {
            Some("hook") => {
                if let Some(h) = Hook::from_json(&v) {
                    st.hooks.push_back(h);
                }
            }
            Some("result") => {
                if let Some(id) = v["id"].as_u64() {
                    st.results.insert(id, v["status"].as_str().unwrap_or("failure").to_string());
                    if st.results.len() > 256 {
                        let oldest = *st.results.keys().min().unwrap();
                        st.results.remove(&oldest);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    /// Everything SoH has told us since the last call.
    pub fn drain(&self) -> Vec<Hook> {
        self.state.lock().unwrap().hooks.drain(..).collect()
    }

    fn send(&self, mut msg: Value) -> Option<u64> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        msg["id"] = json!(id);
        let mut bytes = serde_json::to_vec(&msg).ok()?;
        bytes.push(0);
        let mut st = self.state.lock().unwrap();
        let stream = st.stream.as_mut()?;
        if stream.write_all(&bytes).is_err() {
            return None;
        }
        Some(id)
    }

    /// Run a console command in SoH (e.g. `give_item randomizer 18`).
    pub fn command(&self, command: &str) -> Option<u64> {
        self.send(json!({ "type": "command", "command": command }))
    }

    /// Apply a GameInteractor effect (e.g. "SetFlag" with [flagType, flag]).
    pub fn effect(&self, name: &str, parameters: &[i32]) -> Option<u64> {
        self.send(json!({ "type": "effect", "effect": { "type": "apply", "name": name, "parameters": parameters } }))
    }

    /// SoH's answer to message `id`, once it has come ("success", "failure", "try_again").
    pub fn result(&self, id: u64) -> Option<String> {
        self.state.lock().unwrap().results.remove(&id)
    }
}

impl Drop for Sail {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(s) = self.state.lock().unwrap().stream.take() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// Stop listening (the accept thread holds its own reference, so dropping the
/// session's `Arc` alone doesn't end it).
pub fn shutdown(sail: &Sail) {
    sail.stop.store(true, Ordering::Relaxed);
    if let Some(s) = sail.state.lock().unwrap().stream.take() {
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(sail: &Sail, n: usize) -> Vec<Hook> {
        let mut got = Vec::new();
        for _ in 0..100 {
            got.extend(sail.drain());
            if got.len() >= n {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        got
    }

    /// A fake SoH: connects, sends hooks split across reads, answers a command.
    #[test]
    fn talks_to_a_client() {
        let sail = Sail::start(0).unwrap();
        let mut soh = TcpStream::connect(("127.0.0.1", sail.port)).unwrap();
        let mut msg = br#"{"id":1,"type":"hook","hook":{"type":"OnLoadGame","fileNum":0}}"#.to_vec();
        msg.push(0);
        msg.extend_from_slice(br#"{"id":2,"type":"hook","hook":{"type":"OnSceneFlagSet","sceneNum":85,"flagType":1,"flag":"#);
        soh.write_all(&msg).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        soh.write_all(b"3}}\0").unwrap();
        let hooks = wait_for(&sail, 3);
        assert_eq!(
            hooks,
            vec![Hook::Connected, Hook::LoadGame { file: 0 }, Hook::SceneFlagSet { scene: 85, kind: 1, flag: 3 }]
        );
        assert!(sail.connected());

        let id = sail.command("give_item randomizer 18").unwrap();
        let mut buf = [0u8; 256];
        let n = soh.read(&mut buf).unwrap();
        assert_eq!(buf[n - 1], 0);
        let sent: Value = serde_json::from_slice(&buf[..n - 1]).unwrap();
        assert_eq!(sent["command"], "give_item randomizer 18");
        assert_eq!(sent["id"], id);
        let mut answer = serde_json::to_vec(&json!({"id": id, "type": "result", "status": "success"})).unwrap();
        answer.push(0);
        soh.write_all(&answer).unwrap();
        for _ in 0..100 {
            if let Some(r) = sail.result(id) {
                assert_eq!(r, "success");
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        drop(soh);
        assert_eq!(wait_for(&sail, 1), vec![Hook::Disconnected]);
        assert!(!sail.connected());
        shutdown(&sail);
    }
}
