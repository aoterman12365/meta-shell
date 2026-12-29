//! Typed data contract shared by meta-shell's backend daemons and frontends.
//!
//! Every daemon publishes one of the view structs below. The same struct is:
//!
//! - serialized as JSON for the legacy `data-*.json` files and external JSON consumers,
//! - encoded with `postcard`-style bincode inside a [`Frame`] for typed IPC sockets,
//! - projected into arbitrary JSON or text with a template by the sink layer.
//!
//! Frontends that depend on this crate never parse JSON: they read frames from the
//! daemon's Unix socket and get the struct directly. The wire format is versioned
//! ([`PROTOCOL_VERSION`]); incompatible changes must bump it.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

/// Version of the wire framing and of the payload structs.
pub const PROTOCOL_VERSION: u16 = 1;

/// Frame magic, 4 bytes.
pub const MAGIC: [u8; 4] = *b"MSP1";

/// Fixed size of a binary frame header.
pub const HEADER_LEN: usize = 16;

/// The four data namespaces published by the daemons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Namespace {
    System,
    Workspaces,
    Media,
    Tray,
}

impl Namespace {
    pub const ALL: [Namespace; 4] = [
        Namespace::System,
        Namespace::Workspaces,
        Namespace::Media,
        Namespace::Tray,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Namespace::System => "system",
            Namespace::Workspaces => "workspaces",
            Namespace::Media => "media",
            Namespace::Tray => "tray",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "system" => Some(Namespace::System),
            "workspaces" => Some(Namespace::Workspaces),
            "media" => Some(Namespace::Media),
            "tray" => Some(Namespace::Tray),
            _ => None,
        }
    }

    pub fn id(self) -> u8 {
        match self {
            Namespace::System => 1,
            Namespace::Workspaces => 2,
            Namespace::Media => 3,
            Namespace::Tray => 4,
        }
    }

    pub fn from_id(id: u8) -> Option<Self> {
        match id {
            1 => Some(Namespace::System),
            2 => Some(Namespace::Workspaces),
            3 => Some(Namespace::Media),
            4 => Some(Namespace::Tray),
            _ => None,
        }
    }

    /// Default Unix socket file name in the runtime directory for this namespace.
    pub fn socket_file(self) -> &'static str {
        match self {
            Namespace::System => "data-system.sock",
            Namespace::Workspaces => "data-workspaces.sock",
            Namespace::Media => "data-media.sock",
            Namespace::Tray => "data-tray.sock",
        }
    }

    /// Legacy JSON snapshot file name in the runtime directory for this namespace.
    pub fn legacy_file(self) -> &'static str {
        match self {
            Namespace::System => "data-system.json",
            Namespace::Workspaces => "data-workspaces.json",
            Namespace::Media => "data-media.json",
            Namespace::Tray => "data-tray.json",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Metric {
    pub available: bool,
    pub value: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SystemMetrics {
    pub cpu: Metric,
    pub memory: Metric,
    pub battery: Metric,
    pub temperature: Metric,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkState {
    pub available: bool,
    pub connected: bool,
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SystemFlags {
    pub microphone: bool,
    pub notifications: bool,
    pub volume: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SystemView {
    pub version: u32,
    pub updated_ms: i64,
    pub metrics: SystemMetrics,
    pub network: NetworkState,
    pub flags: SystemFlags,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowItem {
    pub id: String,
    pub app_id: String,
    pub icon: Option<String>,
    pub minimized: bool,
    pub focused: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceItem {
    pub id: i64,
    pub index: i64,
    pub name: String,
    pub label: String,
    pub active: bool,
    pub urgent: bool,
    pub windows: Vec<WindowItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BarLabel {
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkspacesView {
    pub version: u32,
    pub updated_ms: i64,
    /// Monotonic counter of the workspace state machine.
    #[serde(default)]
    pub seq: i64,
    pub compositor: String,
    /// Whether the compositor's Meta key is currently held (drives the OSD).
    #[serde(default)]
    pub meta_held: bool,
    #[serde(default)]
    pub fullscreen: bool,
    pub items: Vec<WorkspaceItem>,
    pub bar: BarLabel,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaView {
    pub version: u32,
    pub updated_ms: i64,
    pub has_media: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub status: String,
    pub art_path: Option<String>,
    pub has_cover: bool,
    pub palette: Vec<String>,
    pub progress: f32,
    pub visualizer: Vec<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrayItem {
    pub id: String,
    pub title: String,
    pub status: String,
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrayView {
    pub version: u32,
    pub updated_ms: i64,
    pub items: Vec<TrayItem>,
}

/// One decoded binary frame from a typed IPC socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub version: u16,
    pub namespace: Namespace,
    pub seq: u32,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn decode<T: DeserializeOwned>(&self) -> Result<T, String> {
        if self.version != PROTOCOL_VERSION {
            return Err(format!(
                "protocol version {} is not supported (expected {})",
                self.version, PROTOCOL_VERSION
            ));
        }
        bincode::deserialize(&self.payload).map_err(|e| format!("cannot decode payload: {e}"))
    }
}

/// Encodes `value` as a binary frame for `namespace`.
pub fn encode_frame<T: Serialize>(
    namespace: Namespace,
    seq: u32,
    value: &T,
) -> Result<Vec<u8>, String> {
    let payload = bincode::serialize(value).map_err(|e| format!("cannot encode payload: {e}"))?;
    let payload_len =
        u32::try_from(payload.len()).map_err(|_| "payload too large for a frame".to_string())?;
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    out.push(namespace.id());
    out.push(0);
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&payload_len.to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Encodes a binary frame whose payload starts at `payload_offset` in an already-built
/// buffer, avoiding a second payload copy.
pub fn encode_frame_payload(namespace: Namespace, seq: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    out.push(namespace.id());
    out.push(0);
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Decodes a frame header + payload from a byte slice. Returns `None` if more bytes are
/// needed and an error string for malformed input.
pub fn decode_frame_slice(bytes: &[u8]) -> Result<Option<(Frame, usize)>, String> {
    if bytes.len() < HEADER_LEN {
        return Ok(None);
    }
    if bytes[0..4] != MAGIC {
        return Err("bad frame magic".into());
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    let namespace =
        Namespace::from_id(bytes[6]).ok_or_else(|| format!("unknown namespace id {}", bytes[6]))?;
    let seq = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
    if bytes.len() < HEADER_LEN + len {
        return Ok(None);
    }
    let payload = bytes[HEADER_LEN..HEADER_LEN + len].to_vec();
    Ok(Some((
        Frame {
            version,
            namespace,
            seq,
            payload,
        },
        HEADER_LEN + len,
    )))
}

/// Reads one length-delimited frame from a stream. Returns `Ok(None)` at a clean EOF
/// before a header starts.
pub fn read_frame<R: Read>(reader: &mut R) -> io::Result<Option<Frame>> {
    let mut header = [0u8; HEADER_LEN];
    let mut filled = 0;
    while filled < HEADER_LEN {
        match reader.read(&mut header[filled..])? {
            0 if filled == 0 => return Ok(None),
            0 => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated frame header",
                ))
            }
            n => filled += n,
        }
    }
    if header[0..4] != MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "bad frame magic",
        ));
    }
    let version = u16::from_le_bytes([header[4], header[5]]);
    let namespace = Namespace::from_id(header[6]).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unknown namespace id {}", header[6]),
        )
    })?;
    let seq = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    let len = u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as usize;
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    Ok(Some(Frame {
        version,
        namespace,
        seq,
        payload,
    }))
}

/// Writes one frame to a stream.
pub fn write_frame<W: Write>(writer: &mut W, frame: &[u8]) -> io::Result<()> {
    writer.write_all(frame)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let view = SystemView {
            version: 1,
            updated_ms: 42,
            metrics: SystemMetrics {
                cpu: Metric {
                    available: true,
                    value: 12.5,
                },
                ..Default::default()
            },
            network: NetworkState {
                available: true,
                connected: true,
                kind: "wifi".into(),
            },
            flags: SystemFlags::default(),
        };
        let frame = encode_frame(Namespace::System, 7, &view).unwrap();
        let mut cursor = &frame[..];
        let got = read_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(got.version, PROTOCOL_VERSION);
        assert_eq!(got.namespace, Namespace::System);
        assert_eq!(got.seq, 7);
        let decoded: SystemView = got.decode().unwrap();
        assert_eq!(decoded, view);
        assert!(read_frame(&mut cursor).unwrap().is_none());
    }

    #[test]
    fn json_shape_is_stable() {
        let view = WorkspacesView {
            version: 1,
            updated_ms: 5,
            compositor: "niri".into(),
            meta_held: true,
            items: vec![WorkspaceItem {
                id: 1,
                index: 1,
                name: "1".into(),
                label: "1".into(),
                active: true,
                urgent: false,
                windows: vec![WindowItem {
                    id: "w".into(),
                    app_id: "foot".into(),
                    icon: None,
                    minimized: false,
                    focused: true,
                }],
            }],
            bar: BarLabel { label: "1".into() },
            ..Default::default()
        };
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["items"][0]["windows"][0]["app_id"], "foot");
        assert!(json["items"][0]["windows"][0]["icon"].is_null());
        assert_eq!(json["bar"]["label"], "1");
        assert_eq!(json["meta_held"], true);
    }
}
