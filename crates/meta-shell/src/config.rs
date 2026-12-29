//! Runtime UI configuration (`~/.config/meta-shell/ui.json`), hot-reloaded while running.
//!
//! Missing file/fields fall back to the values from the original ui-template.json. Invalid
//! reloads are logged and the previous configuration is kept.

use serde::Deserialize;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub bar: BarConfig,
    pub osd: OsdConfig,
    pub top_bars: TopBarsConfig,
    pub media: MediaConfig,
    pub hot_edge: HotEdgeConfig,
    pub hotspot: HotspotConfig,
    pub tray: TrayConfig,
    pub theme: ThemeConfig,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            bar: BarConfig::default(),
            osd: OsdConfig::default(),
            top_bars: TopBarsConfig::default(),
            media: MediaConfig::default(),
            hot_edge: HotEdgeConfig::default(),
            hotspot: HotspotConfig::default(),
            tray: TrayConfig::default(),
            theme: ThemeConfig::default(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct BarConfig {
    pub width: f32,
    pub height: f32,
    /// Reverse (concave) radius where the notch merges into the screen's top edge.
    pub radius_top: f32,
    /// Normal rounded radius of the bottom corners.
    pub radius_bottom: f32,
    /// Horizontal inset of the content from the notch's body side.
    pub content_inset_x: f32,
    /// Vertical offset of the text/flags row from the top edge.
    pub text_offset_y: f32,
    /// Status dots shown on the left / right side of the glass bar, in order.
    /// Supported names: microphone, notifications, volume.
    pub flags_left: Vec<String>,
    pub flags_right: Vec<String>,
    /// Optional custom PNG for the glass background; empty = generated notch image.
    pub glass_image: String,
    /// Vertical offset of the whole island surface.
    pub y_offset: f32,
    /// Hide the glass bar when a window is fullscreen (default false: stay visible).
    pub hide_on_fullscreen: bool,
}

impl Default for BarConfig {
    fn default() -> Self {
        Self {
            width: 126.0,
            height: 28.0,
            radius_top: 8.0,
            radius_bottom: 13.0,
            content_inset_x: 8.0,
            text_offset_y: 4.0,
            flags_left: vec!["microphone".into()],
            flags_right: vec!["notifications".into(), "volume".into()],
            glass_image: String::new(),
            y_offset: 0.0,
            hide_on_fullscreen: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct OsdConfig {
    pub anchor_y: f32,
    /// "pill": stadium shape (semicircular ends, radius = height / 2); "rect": rounded rect.
    pub shape: String,
    pub padding_x: f32,
    pub padding_y: f32,
    pub spacing: f32,
    pub radius: f32,
    pub card_radius: f32,
    pub tile_radius: f32,
    /// Gap between adjacent workspace cards.
    pub workspace_gap: f32,
    /// Optional background PNG for the OSD capsule; empty = generated default.
    pub background_image: String,
}

impl Default for OsdConfig {
    fn default() -> Self {
        Self {
            anchor_y: 48.0,
            shape: "rect".into(),
            padding_x: 18.9,
            padding_y: 8.1,
            spacing: 3.375,
            radius: 27.0,
            card_radius: 16.2,
            tile_radius: 10.8,
            workspace_gap: 4.05,
            background_image: String::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct MediaConfig {
    pub radius: f32,
    pub cover_radius: f32,
    /// Diameter of the cover/clock; default matches the system rows height (76.95) so the
    /// cover's top/bottom edges align with the battery/memory bars.
    pub cover_size: f32,
    pub gradient_angle: f32,
    pub palette_mix: f32,
    pub gradient_opacity: f32,
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            radius: 16.2,
            cover_radius: 17.0,
            cover_size: 76.95,
            gradient_angle: 145.0,
            palette_mix: 0.25,
            gradient_opacity: 0.20,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct HotEdgeConfig {
    pub enabled: bool,
    pub edge: String,
    pub length: f32,
    pub size: f32,
    pub hide_delay_ms: u64,
}

impl Default for HotEdgeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            edge: "top".into(),
            length: 320.0,
            size: 2.0,
            hide_delay_ms: 600,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct HotspotConfig {
    pub enabled: bool,
    pub click_radius: f32,
    pub center_y: f32,
    pub dot_radius: f32,
    pub dot_opacity: f32,
}

impl Default for HotspotConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            click_radius: 11.0,
            center_y: 14.0,
            dot_radius: 1.6,
            dot_opacity: 0.92,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct TopBarItem {
    pub metric: String,
    pub color: String,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub min: f32,
    pub max: f32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct TopBarsConfig {
    pub margin_left: f32,
    pub margin_right: f32,
    pub spacing: f32,
    pub dot_radius: f32,
    pub low_threshold: f32,
    pub low_color: String,
    pub left: Vec<TopBarItem>,
    pub right: Vec<TopBarItem>,
}

impl Default for TopBarsConfig {
    fn default() -> Self {
        Self {
            margin_left: 0.0,
            margin_right: 0.0,
            spacing: 0.0,
            dot_radius: 3.0,
            low_threshold: 20.0,
            low_color: "#ff5f6d".into(),
            left: vec![
                TopBarItem {
                    metric: "cpu".into(),
                    color: "#7aa2f7".into(),
                    width: 120.0,
                    height: 4.0,
                    radius: 2.0,
                    min: 50.0,
                    max: 100.0,
                },
                TopBarItem {
                    metric: "memory".into(),
                    color: "#b48eff".into(),
                    width: 120.0,
                    height: 4.0,
                    radius: 2.0,
                    min: 50.0,
                    max: 100.0,
                },
            ],
            right: vec![
                TopBarItem {
                    metric: "temperature".into(),
                    color: "#ffb86c".into(),
                    width: 120.0,
                    height: 4.0,
                    radius: 2.0,
                    min: 50.0,
                    max: 90.0,
                },
                TopBarItem {
                    metric: "battery".into(),
                    color: "#8ce99a".into(),
                    width: 120.0,
                    height: 4.0,
                    radius: 2.0,
                    min: 0.0,
                    max: 100.0,
                },
            ],
        }
    }
}

impl Default for TopBarItem {
    fn default() -> Self {
        Self {
            metric: String::new(),
            color: "#ffffff".into(),
            width: 120.0,
            height: 4.0,
            radius: 2.0,
            min: 0.0,
            max: 100.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct TrayConfig {
    /// Tray item ids or titles placed first, in this order (e.g. ["network", "battery"]).
    pub order: Vec<String>,
    /// Tray item ids or titles that are not shown in the OSD tray.
    pub hidden: Vec<String>,
    pub reverse: bool,
    /// Rows per tray column.
    pub rows: usize,
    /// Reserve the full `rows` height even when fewer items are present.
    pub reserve_rows: bool,
    /// Tray icon cell size (logical px).
    pub cell: f32,
    /// Gap between tray cells.
    pub gap: f32,
}

impl Default for TrayConfig {
    fn default() -> Self {
        Self {
            order: vec!["network".into(), "battery".into()],
            hidden: Vec::new(),
            reverse: false,
            rows: 4,
            reserve_rows: true,
            cell: 18.0,
            gap: 4.2,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    pub text: Option<String>,
    pub text_dim: Option<String>,
    pub text_bar: Option<String>,
    pub osd_bg: Option<String>,
    pub osd_border: Option<String>,
    pub card_bg: Option<String>,
    pub system_card_bg: Option<String>,
    pub workspace_card_bg: Option<String>,
    pub system_card_border: Option<String>,
    pub workspace_card_border: Option<String>,
    pub card_border: Option<String>,
    pub card_hover: Option<String>,
    pub card_border_hover: Option<String>,
    pub hover_tint: Option<String>,
    pub hover_border: Option<String>,
    pub track: Option<String>,
    pub separator: Option<String>,
    pub divider: Option<String>,
    pub urgent: Option<String>,
    pub accent: Option<String>,
    pub accent_soft: Option<String>,
    pub bar_fill: Option<String>,
    pub metric_bar_track: Option<String>,
    pub metric_bar_fill: Option<String>,
    pub flag: Option<String>,
    pub flag_off: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

pub struct ConfigWatcher {
    path: PathBuf,
    stamp: Option<FileStamp>,
    pub config: UiConfig,
}

impl ConfigWatcher {
    pub fn new() -> Self {
        let path = config_path();
        let config = load_from(&path).unwrap_or_else(|e| {
            if !e.is_empty() {
                log::warn!("ui config {}: {e}", path.display());
            }
            UiConfig::default()
        });
        let stamp = stamp(&path);
        Self { path, stamp, config }
    }

    /// Returns true when the file changed and parsed successfully.
    pub fn poll(&mut self) -> bool {
        let current = stamp(&self.path);
        if current == self.stamp {
            return false;
        }
        self.stamp = current;
        match load_from(&self.path) {
            Ok(cfg) => {
                self.config = cfg;
                log::info!("ui config reloaded: {}", self.path.display());
                true
            }
            Err(e) => {
                log::warn!("ui config {}: {e} (keeping previous)", self.path.display());
                false
            }
        }
    }
}

fn config_path() -> PathBuf {
    if let Ok(p) = std::env::var("META_SHELL_UI_CONFIG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("meta-shell/ui.json");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/meta-shell/ui.json");
    }
    PathBuf::from("/tmp/meta-shell/ui.json")
}

fn stamp(path: &std::path::Path) -> Option<FileStamp> {
    let md = std::fs::metadata(path).ok()?;
    Some(FileStamp { modified: md.modified().ok(), len: md.len() })
}

fn load_from(path: &std::path::Path) -> Result<UiConfig, String> {
    if !path.exists() {
        return Ok(UiConfig::default());
    }
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let cfg: UiConfig = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    validate(&cfg)?;
    Ok(cfg)
}

fn validate(cfg: &UiConfig) -> Result<(), String> {
    if cfg.bar.width < 60.0 || cfg.bar.height < 20.0 {
        return Err("bar.width >= 60 and bar.height >= 20 required".into());
    }
    if cfg.bar.radius_top < 0.0
        || cfg.bar.radius_top * 2.0 + 20.0 > cfg.bar.width
        || cfg.bar.radius_bottom * 2.0 + 20.0 > cfg.bar.width
    {
        return Err("bar corner radii do not fit the bar width".into());
    }
    if cfg.osd.padding_x < 0.0 || cfg.osd.padding_y < 0.0 || cfg.osd.anchor_y < 0.0 {
        return Err("osd paddings/anchor_y must be non-negative".into());
    }
    if !matches!(cfg.osd.shape.as_str(), "pill" | "rect") {
        return Err("osd.shape must be \"pill\" or \"rect\"".into());
    }
    if cfg.media.radius < 0.0 || cfg.media.cover_radius < 0.0 || cfg.media.cover_size < 16.0 {
        return Err("media radii must be non-negative and cover_size >= 16".into());
    }
    if cfg.tray.rows == 0 || cfg.tray.rows > 8 || cfg.tray.cell <= 0.0 || cfg.tray.gap < 0.0 {
        return Err("invalid tray rows/cell/gap".into());
    }
    for item in cfg.top_bars.left.iter().chain(cfg.top_bars.right.iter()) {
        if item.width <= 0.0 || item.height <= 0.0 || item.max <= item.min {
            return Err(format!("invalid top-bar item `{}`", item.metric));
        }
        if !matches!(item.metric.as_str(), "cpu" | "memory" | "battery" | "temperature") {
            return Err(format!("unknown top-bar metric `{}`", item.metric));
        }
    }
    if cfg.top_bars.dot_radius < 0.0 || cfg.hot_edge.length < 1.0 || cfg.hot_edge.size < 1.0 {
        return Err("invalid top-bar/hot-edge sizes".into());
    }
    Ok(())
}

/// Parses `#rrggbb`, `#rrggbbaa`, or `rgba(r, g, b, a)`.
pub fn parse_color(text: &str) -> Option<slint::Color> {
    let s = text.trim();
    if let Some(rest) = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb(")) {
        let inner = rest.strip_suffix(')')?;
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() < 3 {
            return None;
        }
        let r: u8 = parts[0].parse().ok()?;
        let g: u8 = parts[1].parse().ok()?;
        let b: u8 = parts[2].parse().ok()?;
        let a = if parts.len() >= 4 {
            let v: f32 = parts[3].parse().ok()?;
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            255
        };
        return Some(slint::Color::from_argb_u8(a, r, g, b));
    }
    let hex = s.strip_prefix('#')?;
    let byte = |range: std::ops::Range<usize>| u8::from_str_radix(&hex[range], 16).ok();
    match hex.len() {
        6 => Some(slint::Color::from_rgb_u8(byte(0..2)?, byte(2..4)?, byte(4..6)?)),
        8 => Some(slint::Color::from_argb_u8(byte(6..8)?, byte(0..2)?, byte(2..4)?, byte(4..6)?)),
        _ => None,
    }
}
