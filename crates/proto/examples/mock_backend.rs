//! Development mock for the typed meta-shell sockets.
//!
//! Binds the four `data-*.sock` endpoints in `$META_SHELL_RUNTIME_DIR` (or
//! `$XDG_RUNTIME_DIR/meta-shell`) and streams sample frames, including a held Meta key
//! so the OSD is visible. Useful for testing the frontend without the real daemons.

use meta_shell_proto::*;
use std::io::Write;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

fn runtime_dir() -> PathBuf {
    if let Ok(p) = std::env::var("META_SHELL_RUNTIME_DIR") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("meta-shell");
        }
    }
    PathBuf::from("/tmp/meta-shell-mock")
}

fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn serve<T: serde::Serialize + Send + 'static>(namespace: Namespace, make: fn(i64) -> T) {
    let dir = runtime_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(namespace.socket_file());
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).expect("bind mock socket");
    println!(
        "mock {} listening on {}",
        namespace.as_str(),
        path.display()
    );
    thread::spawn(move || {
        let mut seq = 0u32;
        loop {
            let Ok((mut stream, _)) = listener.accept() else {
                continue;
            };
            println!("mock {}: client connected", namespace.as_str());
            let mut tick = 0u64;
            loop {
                let view = make(now_ms());
                seq += 1;
                let Ok(frame) = encode_frame(namespace, seq, &view) else {
                    break;
                };
                if stream.write_all(&frame).is_err() || stream.flush().is_err() {
                    break;
                }
                tick += 1;
                thread::sleep(Duration::from_millis(if namespace == Namespace::Media {
                    33
                } else {
                    1000
                }));
                if tick > 600 {
                    break;
                }
            }
        }
    });
}

fn system(now: i64) -> SystemView {
    SystemView {
        version: 1,
        updated_ms: now,
        metrics: SystemMetrics {
            cpu: Metric {
                available: true,
                value: 23.4,
            },
            memory: Metric {
                available: true,
                value: 48.2,
            },
            battery: Metric {
                available: true,
                value: 87.0,
            },
            temperature: Metric {
                available: true,
                value: 46.0,
            },
        },
        network: NetworkState {
            available: true,
            connected: true,
            kind: "wifi".into(),
        },
        flags: SystemFlags {
            microphone: false,
            notifications: true,
            volume: true,
        },
    }
}

fn workspaces(now: i64) -> WorkspacesView {
    let win = |id: &str, app: &str, focused: bool| WindowItem {
        id: id.into(),
        app_id: app.into(),
        icon: None,
        minimized: false,
        focused,
    };
    WorkspacesView {
        version: 1,
        updated_ms: now,
        seq: 1,
        compositor: "niri".into(),
        meta_held: true,
        fullscreen: false,
        items: vec![
            WorkspaceItem {
                id: 1,
                index: 1,
                name: "1".into(),
                label: "1".into(),
                active: false,
                urgent: false,
                windows: vec![win("w1", "terminal", false)],
            },
            WorkspaceItem {
                id: 2,
                index: 2,
                name: "2".into(),
                label: "2".into(),
                active: true,
                urgent: false,
                windows: vec![
                    win("w2", "zen-browser", true),
                    win("w3", "foot", false),
                    win("w4", "mpv", true),
                ],
            },
            WorkspaceItem {
                id: 3,
                index: 3,
                name: "3".into(),
                label: "3".into(),
                active: false,
                urgent: true,
                windows: vec![win("w5", "code", false)],
            },
            WorkspaceItem {
                id: 4,
                index: 4,
                name: "music".into(),
                label: "music".into(),
                active: false,
                urgent: false,
                windows: vec![],
            },
        ],
        bar: BarLabel { label: "2".into() },
    }
}

fn media(now: i64) -> MediaView {
    MediaView {
        version: 1,
        updated_ms: now,
        has_media: true,
        title: "Midnight City".into(),
        artist: "M83".into(),
        album: "Hurry Up, We're Dreaming".into(),
        status: "playing".into(),
        art_path: None,
        has_cover: false,
        palette: vec!["#7aa2f7".into(), "#bb9af7".into()],
        progress: 0.42,
        visualizer: (0..18)
            .map(|i| ((i as f32 * 0.7).sin().abs() * 0.8 + 0.15).min(1.0))
            .collect(),
    }
}

fn tray(now: i64) -> TrayView {
    TrayView {
        version: 1,
        updated_ms: now,
        items: vec![
            TrayItem {
                id: "t1".into(),
                title: "nm".into(),
                status: "Passive".into(),
                icon: None,
            },
            TrayItem {
                id: "t2".into(),
                title: "bluetooth".into(),
                status: "Active".into(),
                icon: None,
            },
            TrayItem {
                id: "t3".into(),
                title: "clipboard".into(),
                status: "Passive".into(),
                icon: None,
            },
        ],
    }
}

fn main() {
    let dir = runtime_dir();
    let _ = std::fs::create_dir_all(&dir);
    println!("mock backend runtime={}", dir.display());
    serve(Namespace::System, system);
    serve(Namespace::Workspaces, workspaces);
    serve(Namespace::Media, media);
    serve(Namespace::Tray, tray);
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}
