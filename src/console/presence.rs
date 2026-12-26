use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::io::{AsyncBufReadExt, BufReader};

#[derive(Default, Clone)]
pub(super) struct Presence(Arc<Mutex<HashMap<String, Report>>>);
struct Report {
    seen: Instant,
    online: bool,
    name: Option<String>,
}

impl Presence {
    // Each new worker owns a new pipe and state. Late events from the previous
    // process must never be attributed to a new bot after a token change.
    pub fn listen(pipe: tokio::process::ChildStdout) -> Self {
        let state = Self::default();
        let writer = state.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(pipe).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                writer.update(&line, Instant::now());
            }
        });
        state
    }
    fn update(&self, line: &str, seen: Instant) {
        let Ok((platform, online, name)) =
            serde_json::from_str::<(String, bool, Option<String>)>(line)
        else {
            return;
        };
        if !matches!(platform.as_str(), "telegram" | "discord") {
            return;
        }
        let mut bots = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let name = name.or_else(|| bots.get(&platform)?.name.clone());
        bots.insert(platform, Report { seen, online, name });
    }
    pub fn snapshot(&self, running: bool) -> Value {
        let mut view = json!({});
        for (key, r) in self.0.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            let online = running && r.online && r.seen.elapsed() < Duration::from_secs(95);
            view[key] = json!({"name": r.name, "online": online});
        }
        view
    }
}
#[test]
fn status_requires_recent_evidence_from_a_live_worker() {
    let p = Presence::default();
    p.update(
        r#"["telegram",true,"sample"]"#,
        Instant::now() - Duration::from_secs(100),
    );
    assert_eq!(p.snapshot(true)["telegram"]["online"], false);
    p.update(r#"["telegram",true,null]"#, Instant::now());
    assert_eq!(
        p.snapshot(true)["telegram"],
        json!({"online":true,"name":"sample"})
    );
    assert_eq!(p.snapshot(false)["telegram"]["online"], false);
    p.update(r#"["telegram",false,null]"#, Instant::now());
    assert_eq!(p.snapshot(true)["telegram"]["online"], false);
}
