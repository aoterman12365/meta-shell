//! Slint frontend for meta-shell, ported from the original ui-template.json.
//!
//! UI values live in `~/.config/meta-shell/ui.json` (hot-reloaded); data comes from the
//! backend daemons over typed Unix sockets.

slint::include_modules!();

mod config;
mod paint;
mod wayland;

use chrono::{DateTime, Local, Timelike};
use config::{
    parse_color, ConfigWatcher, HotEdgeConfig, ThemeConfig, TopBarItem, TopBarsConfig,
    UiConfig,
};
use meta_shell_proto::{MediaView, Namespace, SystemView, TrayView, WorkspacesView};
use paint::{
    load_image, load_image_rounded, render_clock_face, render_media_bg, render_notch_image,
    render_osd_bg_rounded, write_notch_png, write_osd_bg_png,
};
use slint::{ComponentHandle, Image, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use wayland::{Anchors, Host, Layer, Margins, WindowSpec};

// Widths from examples/ui-template.json (ui_scale 1.35); heights/layout come from
// Slint's layout engine and ui.json.
const TILE: f32 = 47.52;
const TILE_GAP: f32 = 6.75;
const WS_PLACEHOLDER_W: f32 = 31.05;
const VISUALIZER_BARS: usize = 12;

enum Update {
    System(SystemView),
    Workspaces(WorkspacesView),
    Media(MediaView),
    Tray(TrayView),
}

struct SharedState {
    host: Host,
    cfg: UiConfig,
    islands: Vec<CenterIsland>,
    top_bars: Vec<TopBars>,
    osds: Vec<OsdPanel>,
    hotspots: Vec<BarHotspotView>,
    hot_edges: Vec<HotEdgeView>,
    icon_cache: HashMap<String, (bool, Image)>,
    cover_key: Option<(Option<String>, u32)>,
    media_bg_key: Option<(bool, Vec<String>, u32, u32)>,
    glass_path: PathBuf,
    glass_stamp: Option<(Option<SystemTime>, u64)>,
    osd_bg_path: PathBuf,
    osd_bg_stamp: Option<(Option<SystemTime>, u64)>,
    osd_bg_key: Option<(u32, u32, u32)>,
    card_height: f32,
    clock_size: f32,
    cover_radius: f32,
    accent: [u8; 4],
    tray_height: f32,
    fullscreen: bool,
    bar_hidden: Option<bool>,
    has_workspaces: bool,
    has_tray: bool,
    // Latest data needed to re-render config-driven visuals.
    system: SystemView,
    media: MediaView,
    // OSD visibility state machine (Meta hold + hot edge/hotspot).
    osd_shown: bool,
    meta_held: bool,
    suppress_meta: bool,
    hot_shown: bool,
    pointer_on_hot: bool,
    pointer_on_hotspot: bool,
    pointer_inside_osd: bool,
    hide_at: Option<Instant>,
}

impl SharedState {
    fn for_each_state(&self, mut f: impl FnMut(&State<'_>)) {
        for c in &self.islands {
            f(&c.global::<State>());
        }
        for c in &self.top_bars {
            f(&c.global::<State>());
        }
        for c in &self.osds {
            f(&c.global::<State>());
        }
        for c in &self.hotspots {
            f(&c.global::<State>());
        }
        for c in &self.hot_edges {
            f(&c.global::<State>());
        }
    }

    fn for_each_island_state(&self, mut f: impl FnMut(&State<'_>)) {
        for c in &self.islands {
            f(&c.global::<State>());
        }
    }

    fn for_each_topbar_state(&self, mut f: impl FnMut(&State<'_>)) {
        for c in &self.top_bars {
            f(&c.global::<State>());
        }
    }

    fn for_each_osd_state(&self, mut f: impl FnMut(&State<'_>)) {
        for c in &self.osds {
            f(&c.global::<State>());
        }
    }

    fn for_each_theme(&self, mut f: impl FnMut(&Theme<'_>)) {
        for c in &self.islands {
            f(&c.global::<Theme>());
        }
        for c in &self.top_bars {
            f(&c.global::<Theme>());
        }
        for c in &self.osds {
            f(&c.global::<Theme>());
        }
        for c in &self.hotspots {
            f(&c.global::<Theme>());
        }
        for c in &self.hot_edges {
            f(&c.global::<Theme>());
        }
    }

    fn set(&self, f: impl Fn(&State<'_>)) {
        self.for_each_state(f);
    }

    fn apply_config(&mut self) {
        let cfg = self.cfg.clone();
        // Recompute layout/dots first so image dimensions match the new config.
        if self.card_height <= 0.0 {
            self.card_height = 93.555;
        }
        let bar = &cfg.bar;
        let glass_path = glass_image_path(bar);
        // The default path doubles as an editable asset: create it from the built-in
        // material on first run so it can be replaced/reloaded at runtime.
        if !glass_path.exists() && bar.glass_image.trim().is_empty() {
            if let Some(parent) = glass_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = write_notch_png(
                &glass_path.to_string_lossy(),
                bar.width,
                bar.height,
                bar.radius_top,
                bar.radius_bottom,
                [255, 255, 255, 58],
            ) {
                log::warn!("cannot write default glass image {}: {e}", glass_path.display());
            }
        }
        let fallback = || {
            render_notch_image(
                bar.width,
                bar.height,
                bar.radius_top,
                bar.radius_bottom,
                [255, 255, 255, 58],
            )
        };
        let bar_bg = load_image(&glass_path.to_string_lossy()).unwrap_or_else(fallback);
        self.glass_path = glass_path;
        self.glass_stamp = file_stamp(&self.glass_path);

        let osd_bg_path = osd_background_path(&cfg.osd);
        if !osd_bg_path.exists() && cfg.osd.background_image.trim().is_empty() {
            if let Some(parent) = osd_bg_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = write_osd_bg_png(&osd_bg_path.to_string_lossy()) {
                log::warn!("cannot write default OSD background {}: {e}", osd_bg_path.display());
            }
        }
        self.osd_bg_path = osd_bg_path;
        self.osd_bg_stamp = file_stamp(&self.osd_bg_path);
        self.osd_bg_key = None;
        self.refresh_osd_bg();

        let left = bar.radius_top + bar.content_inset_x;
        let right = (bar.width - left).max(left + 40.0);
        let dot = 5.6f32;
        let dot_gap = 2.4f32;
        let content_center_y = bar.text_offset_y + 8.0;
        let left_h = dot_column_height(bar.flags_left.len(), dot, dot_gap);
        let right_h = dot_column_height(bar.flags_right.len(), dot, dot_gap);
        let left_y = content_center_y - left_h / 2.0;
        let right_y = content_center_y - right_h / 2.0;
        let right_dots_x = right - dot;
        let hotspot_size = cfg.hotspot.click_radius * 2.0;
        let (he_w, he_h) = hot_edge_size(&cfg.hot_edge);
        let hs = &cfg.hotspot;
        let osd_pill = cfg.osd.shape == "pill";

        self.set(|state| {
            state.set_bar_width(bar.width);
            state.set_bar_height(bar.height);
            state.set_bar_bg(bar_bg.clone());
            state.set_bar_content_y(bar.text_offset_y);
            state.set_bar_left_dots_y(left_y);
            state.set_bar_right_dots_x(right_dots_x);
            state.set_bar_right_dots_y(right_y);
            state.set_hotspot_size(hotspot_size);
            state.set_hotspot_dot_size(hs.dot_radius * 2.0);
            state.set_hotspot_dot_opacity(hs.dot_opacity);
            state.set_hot_edge_width(he_w);
            state.set_hot_edge_height(he_h);
            state.set_osd_pill(osd_pill);
        });
        self.rebuild_bar_dots();

        // Theme tokens (colors + geometry lengths).
        let theme_cfg = cfg.theme.clone();
        let osd = cfg.osd.clone();
        let media_cfg = cfg.media.clone();
        self.for_each_theme(|theme| apply_theme(theme, &theme_cfg, &osd, &media_cfg));
        let accent = parse_color(theme_cfg.accent.as_deref().unwrap_or("#5fb0ff"))
            .or_else(|| parse_color("#5fb0ff"))
            .unwrap_or_else(|| slint::Color::from_rgb_u8(95, 176, 255));
        self.accent = [accent.red(), accent.green(), accent.blue(), accent.alpha()];
        self.cover_radius = cfg.media.cover_radius;

        // Update layer-shell specs for position/size changes.
        let bar_spec = WindowSpec {
            namespace: "meta-shell-bar".into(),
            layer: Layer::Overlay,
            anchors: Anchors { top: true, bottom: false, left: false, right: false },
            margins: Margins { top: bar.y_offset.round() as i32, right: 0, bottom: 0, left: 0 },
            exclusive_zone: 0,
            click_through: false,
            output: None,
        };
        update_spec_for_outputs(&self.host, bar_spec);
        let osd_spec = WindowSpec {
            namespace: "meta-shell".into(),
            layer: Layer::Overlay,
            anchors: Anchors { top: true, bottom: false, left: false, right: false },
            margins: Margins { top: cfg.osd.anchor_y.round() as i32, right: 0, bottom: 0, left: 0 },
            exclusive_zone: 0,
            click_through: false,
            output: None,
        };
        update_spec_for_outputs(&self.host, osd_spec);
        let hotspot_top = (cfg.hotspot.center_y - cfg.hotspot.click_radius).round().max(0.0) as i32;
        let hotspot_spec = WindowSpec {
            namespace: "meta-shell-bar-hotspot".into(),
            layer: Layer::Overlay,
            anchors: Anchors { top: true, bottom: false, left: false, right: false },
            margins: Margins { top: hotspot_top, right: 0, bottom: 0, left: 0 },
            exclusive_zone: 0,
            click_through: false,
            output: None,
        };
        update_spec_for_outputs(&self.host, hotspot_spec);
        let hot_spec = WindowSpec {
            namespace: "meta-shell-hotedge".into(),
            layer: Layer::Overlay,
            anchors: hot_edge_anchors(&cfg.hot_edge),
            margins: Margins::default(),
            exclusive_zone: 0,
            click_through: false,
            output: None,
        };
        update_spec_for_outputs(&self.host, hot_spec);

        self.rebuild_top_bars();
        self.update_osd_layout();
        self.refresh_media_visuals(true);
        self.apply_surface_visibility();
    }

    fn reload_glass_if_changed(&mut self) {
        let stamp = file_stamp(&self.glass_path);
        if stamp == self.glass_stamp {
            return;
        }
        self.glass_stamp = stamp;
        let bar = &self.cfg.bar;
        let bg = load_image(&self.glass_path.to_string_lossy()).unwrap_or_else(|| {
            render_notch_image(
                bar.width,
                bar.height,
                bar.radius_top,
                bar.radius_bottom,
                [255, 255, 255, 58],
            )
        });
        self.set(|state| state.set_bar_bg(bg.clone()));
        log::info!("glass background reloaded: {}", self.glass_path.display());
    }

    fn refresh_osd_bg(&mut self) {
        let Some(osd) = self.osds.first() else { return };
        let size = osd.window().size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let sf = osd.window().scale_factor().max(1.0);
        let width = size.width as f32 / sf;
        let height = size.height as f32 / sf;
        let radius = if self.cfg.osd.shape == "pill" {
            height * 0.5
        } else {
            self.cfg.osd.radius.min(height * 0.5)
        };
        let key = (size.width, size.height, (radius * 100.0).round() as u32);
        if self.osd_bg_key == Some(key) {
            return;
        }
        self.osd_bg_key = Some(key);
        let rendered = render_osd_bg_rounded(&self.osd_bg_path.to_string_lossy(), width, height, radius);
        let has = rendered.is_some();
        let image = rendered.unwrap_or_default();
        self.for_each_osd_state(|state| {
            state.set_osd_bg(image.clone());
            state.set_has_osd_bg(has);
        });
    }

    fn reload_osd_bg_if_changed(&mut self) {
        let stamp = file_stamp(&self.osd_bg_path);
        if stamp == self.osd_bg_stamp {
            return;
        }
        self.osd_bg_stamp = stamp;
        self.osd_bg_key = None;
        self.refresh_osd_bg();
        log::info!("OSD background reloaded: {}", self.osd_bg_path.display());
    }

    fn update_osd_layout(&mut self) {
        let ws_h = if self.has_workspaces { 93.555 } else { 0.0 };
        let cover = self.cfg.media.cover_size;
    let card_h = 89.1f32.max(ws_h).max(self.tray_height).max(78.3).max(cover + 4.0);
        self.card_height = card_h;
        self.for_each_osd_state(|state| state.set_osd_card_height(card_h));
    }

    fn apply_surface_visibility(&mut self) {
        let hide_bar = self.cfg.bar.hide_on_fullscreen && self.fullscreen;
        let hotspot_visible = self.cfg.hotspot.enabled && !hide_bar;
        if self.bar_hidden != Some(hide_bar) {
            self.bar_hidden = Some(hide_bar);
            for island in &self.islands {
                let _ = if hide_bar { island.hide() } else { island.show() };
            }
        }
        for hotspot in &self.hotspots {
            let _ = if hotspot_visible { hotspot.show() } else { hotspot.hide() };
        }
        for edge in &self.hot_edges {
            let _ = if self.cfg.hot_edge.enabled { edge.show() } else { edge.hide() };
        }
    }

    fn rebuild_bar_dots(&self) {
        let sys = &self.system;
        let flag_active = |name: &str| match name {
            "microphone" => sys.flags.microphone,
            "notifications" => sys.flags.notifications,
            "volume" => sys.flags.volume,
            _ => false,
        };
        let opts = |flags: &[String]| -> Vec<BarDot> {
            flags
                .iter()
                .filter(|f| matches!(f.as_str(), "microphone" | "notifications" | "volume"))
                .map(|f| BarDot { active: flag_active(f) })
                .collect()
        };
        let left = ModelRc::new(VecModel::from(opts(&self.cfg.bar.flags_left)));
        let right = ModelRc::new(VecModel::from(opts(&self.cfg.bar.flags_right)));
        self.for_each_island_state(|state| {
            state.set_bar_left_dots(left.clone());
            state.set_bar_right_dots(right.clone());
        });
    }

    fn rebuild_top_bars(&self) {
        let tb = &self.cfg.top_bars;
        let left_bars: Vec<(TopBarItem, f32, slint::Color)> = tb
            .left
            .iter()
            .filter_map(|item| metric_segment(item, tb, &self.system))
            .collect();
        let right_bars: Vec<(TopBarItem, f32, slint::Color)> = tb
            .right
            .iter()
            .filter_map(|item| metric_segment(item, tb, &self.system))
            .collect();
        let mut top_height = (tb.dot_radius * 2.0).max(1.0);
        for (item, _, _) in left_bars.iter().chain(right_bars.iter()) {
            top_height = top_height.max(item.height);
        }
        let left = build_segments(&left_bars, tb.dot_radius);
        let right = build_segments(&right_bars, tb.dot_radius);
        let left_model = ModelRc::new(VecModel::from(left));
        let right_model = ModelRc::new(VecModel::from(right));
        self.for_each_topbar_state(|state| {
            state.set_top_bar_height(top_height);
            state.set_top_bar_margin_left(tb.margin_left);
            state.set_top_bar_margin_right(tb.margin_right);
            state.set_top_bar_spacing(tb.spacing);
            state.set_top_left(left_model.clone());
            state.set_top_right(right_model.clone());
        });
    }

    fn refresh_media_visuals(&mut self, force: bool) {
        let media = self.media.clone();
        let cfg = self.cfg.media.clone();
        let bg_key = (
            media.has_media,
            media.palette.clone(),
            self.card_height.to_bits(),
            cfg.cover_size.to_bits(),
        );
        if force || self.media_bg_key.as_ref() != Some(&bg_key) {
            self.media_bg_key = Some(bg_key.clone());
            // Cover/clock size matches the system rows height (76.95 by default) so its top
            // and bottom edges line up with the battery/memory bars; cava scales with it.
            let clock = cfg.cover_size.min(self.card_height - 2.0).max(16.0);
            self.clock_size = clock;
            let scale = clock / 64.8;
            let vis_w = clock;
            // cava spans the same top/bottom edges as the cover.
            let vis_h = clock;
            let spacing = 3.0 * scale;
            let level_w = (vis_w - 11.0 * spacing) / 12.0;
            let level_radius = level_w * 0.5;
            let media_width = if media.has_media {
                16.2 + clock + 10.8 + vis_w
            } else {
                16.2 + clock
            };
            let (c1, c2) = media_gradient_colors(&media, cfg.palette_mix);
            let bg = render_media_bg(
                media_width,
                self.card_height,
                cfg.radius,
                c1,
                c2,
                cfg.gradient_angle,
                cfg.gradient_opacity,
            );
            self.for_each_osd_state(|state| {
                state.set_media_width(media_width);
                state.set_media_bg(bg.clone());
                state.set_has_media(media.has_media);
                state.set_media_scale(scale);
                state.set_media_clock_size(clock);
                state.set_media_vis_width(vis_w);
                state.set_media_vis_height(vis_h);
                state.set_media_level_width(level_w);
                state.set_media_level_spacing(spacing);
                state.set_media_level_radius(level_radius);
            });
        }
        let key = (
            if media.has_cover { media.art_path.clone() } else { None },
            cfg.cover_radius.to_bits(),
        );
        if force || self.cover_key.as_ref() != Some(&key) {
            self.cover_key = Some(key.clone());
            let loaded = key
                .0
                .as_deref()
                .and_then(|p| load_image_rounded(p, cfg.cover_radius, 64.8));
            let has_cover = loaded.is_some();
            let image = loaded.unwrap_or_default();
            self.for_each_osd_state(|state| {
                state.set_cover(image.clone());
                state.set_has_cover(has_cover);
            });
        }
    }

    fn set_system(&mut self, sys: &SystemView) {
        self.system = sys.clone();
        let format = |m: &meta_shell_proto::Metric, prefix: &str, suffix: &str| {
            if m.available {
                format!("{prefix}{}{suffix}", m.value.round() as i64)
            } else {
                format!("{prefix}--")
            }
        };
        let frac = |m: &meta_shell_proto::Metric, min: f32, max: f32| {
            if m.available && max > min {
                ((m.value - min) / (max - min)).clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let battery_text = format(&sys.metrics.battery, "B", "%");
        let temp_text = format(&sys.metrics.temperature, "T", "°C");
        let cpu_text = format(&sys.metrics.cpu, "C", "%");
        let memory_text = format(&sys.metrics.memory, "M", "%");

        let battery_fraction = frac(&sys.metrics.battery, 0.0, 100.0);
        let temp_fraction = frac(&sys.metrics.temperature, 20.0, 100.0);
        let cpu_fraction = frac(&sys.metrics.cpu, 0.0, 100.0);
        let memory_fraction = frac(&sys.metrics.memory, 0.0, 100.0);

        self.for_each_osd_state(|state| {
            state.set_sys_battery_text(battery_text.clone().into());
            state.set_sys_battery_fraction(battery_fraction);
            state.set_sys_temp_text(temp_text.clone().into());
            state.set_sys_temp_fraction(temp_fraction);
            state.set_sys_cpu_text(cpu_text.clone().into());
            state.set_sys_cpu_fraction(cpu_fraction);
            state.set_sys_memory_text(memory_text.clone().into());
            state.set_sys_memory_fraction(memory_fraction);
        });
        self.rebuild_bar_dots();
        self.rebuild_top_bars();
    }

    fn set_workspaces(&mut self, ws: &WorkspacesView) {
        let mut workspaces: Vec<WorkspaceData> = Vec::with_capacity(ws.items.len());
        let mut windows: Vec<WindowData> = Vec::new();
        for (wi, item) in ws.items.iter().enumerate() {
            let total_windows = item.windows.len();
            let shown = total_windows.min(5);
            let overflow = if total_windows > 5 {
                format!("+{}", total_windows - 5)
            } else {
                String::new()
            };
            let overflow_w = if overflow.is_empty() {
                0.0
            } else {
                (overflow.chars().count() as f32 * 8.3).max(17.0)
            };
            let windows_w = if shown == 0 {
                WS_PLACEHOLDER_W
            } else {
                let tiles = shown as f32 * TILE + (shown as f32 - 1.0) * TILE_GAP;
                if overflow_w > 0.0 {
                    tiles + TILE_GAP + overflow_w
                } else {
                    tiles
                }
            };
            let overflow_x = if overflow_w > 0.0 {
                shown as f32 * TILE + shown as f32 * TILE_GAP
            } else {
                0.0
            };
            for (win_idx, win) in item.windows.iter().enumerate() {
                if win_idx >= 5 {
                    break;
                }
                let (has_icon, icon) = cached_icon(&mut self.icon_cache, win.icon.as_deref());
                windows.push(WindowData {
                    id: win.id.clone().into(),
                    workspace_id: item.id as i32,
                    focused: win.focused,
                    minimized: win.minimized,
                    tile_x: win_idx as f32 * (TILE + TILE_GAP),
                    order: win_idx as i32,
                    has_icon,
                    icon,
                });
            }
            workspaces.push(WorkspaceData {
                id: item.id as i32,
                name: item.name.clone().into(),
                label: item.label.clone().into(),
                active: item.active,
                urgent: item.urgent,
                windows_width: windows_w,
                window_count: total_windows as i32,
                overflow: overflow.into(),
                overflow_x,
                overflow_width: overflow_w,
                order: wi as i32,
            });
        }
        self.has_workspaces = !ws.items.is_empty();
        self.fullscreen = ws.fullscreen;
        let workspaces_model = ModelRc::new(VecModel::from(workspaces));
        let windows_model = ModelRc::new(VecModel::from(windows));
        let bar_label = ws.bar.label.clone();
        self.meta_held = ws.meta_held;
        if !ws.meta_held {
            self.suppress_meta = false;
        }
        self.for_each_osd_state(|state| {
            state.set_workspaces(workspaces_model.clone());
            state.set_windows(windows_model.clone());
            state.set_workspace_count(ws.items.len() as i32);
            state.set_meta_held(ws.meta_held);
            state.set_compositor(ws.compositor.clone().into());
            state.set_has_workspaces(!ws.items.is_empty());
        });
        self.for_each_island_state(|state| {
            state.set_bar_workspace(bar_label.clone().into());
        });
        self.update_osd_layout();
        self.apply_surface_visibility();
        self.update_visibility(Instant::now());
    }

    fn apply_media_to_osd(&mut self) {
        self.refresh_media_visuals(false);
        let media = self.media.clone();
        let has_visualizer = !media.visualizer.is_empty();
        let mut levels: Vec<f32> = (0..VISUALIZER_BARS)
            .map(|i| media.visualizer.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0))
            .collect();
        if has_visualizer {
            for level in &mut levels {
                *level = level.max(0.08);
            }
        }
        let levels_model = ModelRc::new(VecModel::from(levels));
        self.for_each_osd_state(|state| {
            state.set_has_visualizer(has_visualizer);
            state.set_levels(levels_model.clone());
        });
    }

    fn set_media(&mut self, media: &MediaView) {
        self.media = media.clone();
        // The media view updates at cava's framerate; skip all UI work while OSD is hidden.
        if self.osd_shown {
            self.apply_media_to_osd();
        }
    }

    fn set_tray(&mut self, tray: &TrayView) {
        let count = tray.items.len();
        let has_tray = count > 0;
        let tc = self.cfg.tray.clone();
        let rows_per_col = tc.rows.max(1);
        let cols = count.div_ceil(rows_per_col);
        let used_rows = if tc.reserve_rows {
            rows_per_col
        } else {
            count.min(rows_per_col)
        };
        let tray_width = if has_tray {
            cols as f32 * tc.cell + (cols as f32 - 1.0) * tc.gap
        } else {
            0.0
        };
        let tray_height = if has_tray {
            used_rows as f32 * tc.cell + (used_rows as f32 - 1.0) * tc.gap
        } else {
            0.0
        };
        let matches = |item: &meta_shell_proto::TrayItem, name: &str| {
            item.id.eq_ignore_ascii_case(name) || item.title.eq_ignore_ascii_case(name)
        };
        let mut ordered: Vec<(usize, &meta_shell_proto::TrayItem)> = tray
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| !tc.hidden.iter().any(|h| matches(item, h)))
            .collect();
        ordered.sort_by_key(|(orig, item)| {
            let rank = tc.order.iter().position(|name| matches(item, name)).unwrap_or(usize::MAX);
            (rank, *orig)
        });
        if tc.reverse {
            ordered.reverse();
        }
        let items: Vec<TrayData> = ordered
            .iter()
            .enumerate()
            .map(|(i, (_, item))| {
                let (has_icon, icon) = cached_icon(&mut self.icon_cache, item.icon.as_deref());
                let letter = item
                    .id
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default();
                TrayData {
                    id: item.id.clone().into(),
                    title: item.title.clone().into(),
                    col: (i / rows_per_col) as i32,
                    row: (i % rows_per_col) as i32,
                    attention: item.status == "NeedsAttention",
                    has_icon,
                    letter: letter.into(),
                    icon,
                }
            })
            .collect();
        self.has_tray = has_tray;
        self.tray_height = tray_height;
        let cols_i = cols as i32;
        let font_size = (tc.cell * 14.85 / 24.3).max(8.0);
        let model = ModelRc::new(VecModel::from(items));
        self.for_each_osd_state(|state| {
            state.set_tray(model.clone());
            state.set_tray_cols(cols_i);
            state.set_has_tray(has_tray);
            state.set_tray_width(tray_width);
            state.set_tray_height(tray_height);
            state.set_tray_cell(tc.cell);
            state.set_tray_gap(tc.gap);
            state.set_tray_font_size(font_size);
        });
        self.update_osd_layout();
    }

    fn set_clock(&self, time: &str, now: &DateTime<Local>) {
        let hour = (now.hour() % 12) as f32 + now.minute() as f32 / 60.0;
        let minute = now.minute() as f32 + now.second() as f32 / 60.0;
        // Tick once per second (no sub-second sweep on the second hand).
        let second = now.second() as f32;
        let d = self.clock_size.max(16.0);
        let face = render_clock_face(
            d,
            self.cover_radius,
            hour * 30.0,
            minute * 6.0,
            second * 6.0,
            self.accent,
        );
        self.for_each_island_state(|state| state.set_bar_time(time.into()));
        self.for_each_osd_state(|state| state.set_clock_face(face.clone()));
    }

    fn update_visibility(&mut self, now: Instant) {
        let delay = Duration::from_millis(self.cfg.hot_edge.hide_delay_ms.max(100));
        let meta = self.meta_held && !self.suppress_meta;
        let mut want = meta;
        if meta {
            self.hide_at = None;
        }
        if !want && self.hot_shown {
            if self.pointer_inside_osd || self.pointer_on_hot {
                self.hide_at = None;
                want = true;
            } else if let Some(t) = self.hide_at {
                if now < t {
                    want = true;
                } else {
                    self.hot_shown = false;
                    self.hide_at = None;
                }
            } else {
                self.hide_at = Some(now + delay);
                want = true;
            }
        }
        if want != self.osd_shown {
            self.osd_shown = want;
            for osd in &self.osds {
                let result = if want { osd.show() } else { osd.hide() };
                if let Err(e) = result {
                    log::warn!("cannot toggle OSD: {e}");
                }
            }
            if want {
                self.apply_media_to_osd();
            }
        }
    }

    fn hide_osd(&mut self) {
        self.suppress_meta = true;
        self.hot_shown = false;
        self.hide_at = None;
        self.update_visibility(Instant::now());
    }

    fn hotspot_clicked(&mut self, runtime: &Path) {
        self.suppress_meta = false;
        self.hot_shown = true;
        self.hide_at = None;
        send_control(runtime, &serde_json::json!({ "action": "refresh" }));
        self.update_visibility(Instant::now());
    }

    fn update_pointer_targets(&mut self, runtime: &Path, osd: bool, hot: bool, spot: bool) {
        let now = Instant::now();
        let old_osd = self.pointer_inside_osd;
        let old_hot = self.pointer_on_hot;
        let old_spot = self.pointer_on_hotspot;
        self.pointer_inside_osd = osd;
        self.pointer_on_hot = hot;
        self.pointer_on_hotspot = spot;

        if hot && !old_hot && self.cfg.hot_edge.enabled {
            self.suppress_meta = false;
            self.hot_shown = true;
            self.hide_at = None;
            send_control(runtime, &serde_json::json!({ "action": "refresh" }));
        }
        if self.pointer_inside_osd || self.pointer_on_hot || self.pointer_on_hotspot {
            self.hide_at = None;
        } else if (old_osd || old_hot || old_spot) && self.hot_shown {
            let meta = self.meta_held && !self.suppress_meta;
            if !meta && self.hide_at.is_none() {
                self.hide_at = Some(
                    now + Duration::from_millis(self.cfg.hot_edge.hide_delay_ms.max(100)),
                );
            }
        }
        self.update_visibility(now);
    }
}

fn dot_column_height(count: usize, dot: f32, gap: f32) -> f32 {
    if count == 0 {
        0.0
    } else {
        count as f32 * dot + (count as f32 - 1.0) * gap
    }
}

fn hot_edge_size(he: &HotEdgeConfig) -> (f32, f32) {
    let length = he.length.max(32.0);
    let thick = he.size.max(1.0);
    match he.edge.as_str() {
        "left" | "right" => (thick, length),
        _ => (length, thick),
    }
}

fn hot_edge_anchors(he: &HotEdgeConfig) -> Anchors {
    match he.edge.as_str() {
        "bottom" => Anchors { top: false, bottom: true, left: false, right: false },
        "left" => Anchors { top: false, bottom: false, left: true, right: false },
        "right" => Anchors { top: false, bottom: false, left: false, right: true },
        _ => Anchors { top: true, bottom: false, left: false, right: false },
    }
}

fn update_spec_for_outputs(host: &Host, mut spec: WindowSpec) {
    for output in host.outputs() {
        spec.output = Some(output.id);
        host.update_spec(&spec.namespace, spec.clone());
    }
}

fn apply_theme(theme: &Theme<'_>, cfg: &ThemeConfig, osd: &config::OsdConfig, media: &config::MediaConfig) {
    let col = |value: &Option<String>, default: &str| {
        value
            .as_deref()
            .and_then(parse_color)
            .or_else(|| parse_color(default))
            .unwrap_or_else(|| slint::Color::from_rgb_u8(255, 255, 255))
    };
    theme.set_text(col(&cfg.text, "#fffffff7"));
    theme.set_text_dim(col(&cfg.text_dim, "#ffffff8f"));
    theme.set_text_bar(col(&cfg.text_bar, "#fffffff2"));
    theme.set_osd_bg(col(&cfg.osd_bg, "#17171ad9"));
    theme.set_osd_border(col(&cfg.osd_border, "#ffffff38"));
    theme.set_card_bg(col(&cfg.card_bg, "#ffffff14"));
    let system_card_bg = cfg.system_card_bg.clone().or_else(|| cfg.card_bg.clone());
    let workspace_card_bg = cfg.workspace_card_bg.clone().or_else(|| cfg.card_bg.clone());
    theme.set_system_card_bg(col(&system_card_bg, "#00000000"));
    theme.set_workspace_card_bg(col(&workspace_card_bg, "#00000000"));
    let system_card_border = cfg.system_card_border.clone().or_else(|| cfg.card_border.clone());
    let workspace_card_border = cfg.workspace_card_border.clone().or_else(|| cfg.card_border.clone());
    theme.set_system_card_border(col(&system_card_border, "#00000000"));
    theme.set_workspace_card_border(col(&workspace_card_border, "#00000000"));
    theme.set_card_border(col(&cfg.card_border, "#ffffff0a"));
    theme.set_card_hover(col(&cfg.card_hover, "#ffffff12"));
    theme.set_card_border_hover(col(&cfg.card_border_hover, "#ffffff2b"));
    theme.set_hover_tint(col(&cfg.hover_tint, "#ffffff1f"));
    theme.set_hover_border(col(&cfg.hover_border, "#ffffff33"));
    theme.set_track(col(&cfg.track, "#ffffff1a"));
    let separator = cfg.separator.clone().or_else(|| cfg.track.clone());
    theme.set_separator(col(&separator, "#ffffff2b"));
    theme.set_divider(col(&cfg.divider, "#ffffff26"));
    theme.set_urgent(col(&cfg.urgent, "#ff453a"));
    theme.set_accent(col(&cfg.accent, "#5fb0ff"));
    theme.set_accent_soft(col(&cfg.accent_soft, "#5fb0ff2e"));
    theme.set_bar_fill(col(&cfg.bar_fill, "#a1c0eb9e"));
    let metric_track = cfg.metric_bar_track.clone().or_else(|| cfg.track.clone());
    let metric_fill = cfg.metric_bar_fill.clone().or_else(|| cfg.bar_fill.clone());
    theme.set_metric_bar_track(col(&metric_track, "#ffffff21"));
    theme.set_metric_bar_fill(col(&metric_fill, "#67b4ffb8"));
    theme.set_flag(col(&cfg.flag, "#ff453aee"));
    theme.set_flag_off(col(&cfg.flag_off, "#ffffff2b"));
    theme.set_osd_radius(osd.radius);
    theme.set_osd_pad_x(osd.padding_x);
    theme.set_osd_pad_y(osd.padding_y);
    theme.set_osd_spacing(osd.spacing);
    theme.set_card_radius(osd.card_radius);
    theme.set_tile_radius(osd.tile_radius);
    theme.set_card_gap(osd.workspace_gap.max(0.0));
    theme.set_media_radius(media.radius);
    theme.set_cover_radius(media.cover_radius);
}

fn metric_fraction(item: &TopBarItem, sys: &SystemView) -> Option<(f32, bool)> {
    let metric = match item.metric.as_str() {
        "cpu" => &sys.metrics.cpu,
        "memory" => &sys.metrics.memory,
        "temperature" => &sys.metrics.temperature,
        "battery" => &sys.metrics.battery,
        _ => return None,
    };
    if !metric.available {
        return Some((0.0, false));
    }
    let raw = if item.metric == "battery" {
        // Consumed charge: empty bar at full battery.
        100.0 - metric.value
    } else {
        metric.value
    };
    let span = item.max - item.min;
    let frac = if span > 0.0 { ((raw - item.min) / span).clamp(0.0, 1.0) } else { 0.0 };
    Some((frac, true))
}

fn metric_segment(
    item: &TopBarItem,
    tb: &TopBarsConfig,
    sys: &SystemView,
) -> Option<(TopBarItem, f32, slint::Color)> {
    let (fraction, available) = metric_fraction(item, sys)?;
    let mut color = parse_color(&item.color)
        .unwrap_or_else(|| slint::Color::from_rgb_u8(255, 255, 255));
    if item.metric == "battery" && available && sys.metrics.battery.value < tb.low_threshold {
        if let Some(low) = parse_color(&tb.low_color) {
            color = low;
        }
    }
    Some((item.clone(), fraction, color))
}

fn build_segments(
    bars: &[(TopBarItem, f32, slint::Color)],
    dot_radius: f32,
) -> Vec<TopSegment> {
    let mut out = Vec::new();
    if bars.is_empty() {
        return out;
    }
    let dot_w = (dot_radius * 2.0).max(0.0);
    let dot = |color: slint::Color| TopSegment {
        kind: 0,
        color,
        fraction: 0.0,
        width: dot_w,
        height: dot_w,
        radius: dot_radius,
    };
    out.push(dot(bars[0].2));
    for (i, (item, fraction, color)) in bars.iter().enumerate() {
        if i > 0 {
            out.push(dot(*color));
        }
        out.push(TopSegment {
            kind: 1,
            color: *color,
            fraction: *fraction,
            width: item.width,
            height: item.height,
            radius: item.radius,
        });
    }
    out.push(dot(bars.last().map(|b| b.2).unwrap_or_else(|| {
        slint::Color::from_rgb_u8(255, 255, 255)
    })));
    out
}

fn media_gradient_colors(media: &MediaView, mix: f32) -> ([f32; 3], [f32; 3]) {
    let base = [18.0f32, 19.0, 24.0];
    let mix_color = |hex: &str| -> [f32; 3] {
        let s = hex.trim().trim_start_matches('#');
        if s.len() != 6 {
            return base;
        }
        let parse = |range: std::ops::Range<usize>| {
            u8::from_str_radix(&s[range], 16).map(|v| v as f32).unwrap_or(0.0)
        };
        let c = [parse(0..2), parse(2..4), parse(4..6)];
        [
            base[0] * (1.0 - mix) + c[0] * mix,
            base[1] * (1.0 - mix) + c[1] * mix,
            base[2] * (1.0 - mix) + c[2] * mix,
        ]
    };
    let c1 = mix_color(media.palette.first().map(String::as_str).unwrap_or("#121318"));
    let c2 = media
        .palette
        .get(1)
        .map(|c| mix_color(c))
        .unwrap_or(c1);
    (c1, c2)
}

fn config_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("meta-shell");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/meta-shell");
    }
    PathBuf::from("/tmp/meta-shell")
}

fn asset_path(raw: &str, default_file: &str) -> PathBuf {
    let raw = raw.trim();
    if raw.is_empty() {
        return config_dir().join(default_file);
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        path
    } else {
        config_dir().join(path)
    }
}

fn glass_image_path(bar: &config::BarConfig) -> PathBuf {
    asset_path(&bar.glass_image, "glass-bar.png")
}

fn osd_background_path(osd: &config::OsdConfig) -> PathBuf {
    asset_path(&osd.background_image, "osd-bg.png")
}

fn file_stamp(path: &Path) -> Option<(Option<SystemTime>, u64)> {
    let md = std::fs::metadata(path).ok()?;
    Some((md.modified().ok(), md.len()))
}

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
    PathBuf::from(format!("/tmp/meta-shell-{}", unsafe { libc::getuid() }))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let runtime = runtime_dir();
    let mut watcher = ConfigWatcher::new();
    let cfg = watcher.config.clone();

    let host = wayland::init()?;
    let outputs = host.outputs();
    if outputs.is_empty() {
        eprintln!("meta-shell: no Wayland outputs; nothing to show");
    }

    let mut islands = Vec::new();
    let mut top_bars = Vec::new();
    let mut osds = Vec::new();
    let mut hotspots = Vec::new();
    let mut hot_edges = Vec::new();
    let (he_w, he_h) = hot_edge_size(&cfg.hot_edge);
    let hotspot_top = (cfg.hotspot.center_y - cfg.hotspot.click_radius).round().max(0.0) as i32;

    for output in &outputs {
        host.prepare_window(WindowSpec {
            namespace: "meta-shell-top-bars".into(),
            layer: Layer::Overlay,
            anchors: Anchors::TOP_EDGE,
            margins: Margins::default(),
            exclusive_zone: 0,
            click_through: true,
            output: Some(output.id),
        });
        let bars = TopBars::new()?;
        bars.show()?;
        top_bars.push(bars);

        host.prepare_window(WindowSpec {
            namespace: "meta-shell-bar".into(),
            layer: Layer::Overlay,
            anchors: Anchors { top: true, bottom: false, left: false, right: false },
            margins: Margins { top: cfg.bar.y_offset.round() as i32, right: 0, bottom: 0, left: 0 },
            exclusive_zone: 0,
            click_through: false,
            output: Some(output.id),
        });
        let island = CenterIsland::new()?;
        island.show()?;
        islands.push(island);

        host.prepare_window(WindowSpec {
            namespace: "meta-shell".into(),
            layer: Layer::Overlay,
            anchors: Anchors { top: true, bottom: false, left: false, right: false },
            margins: Margins { top: cfg.osd.anchor_y.round() as i32, right: 0, bottom: 0, left: 0 },
            exclusive_zone: 0,
            click_through: false,
            output: Some(output.id),
        });
        let osd = OsdPanel::new()?;
        osds.push(osd);

        host.prepare_window(WindowSpec {
            namespace: "meta-shell-bar-hotspot".into(),
            layer: Layer::Overlay,
            anchors: Anchors { top: true, bottom: false, left: false, right: false },
            margins: Margins { top: hotspot_top, right: 0, bottom: 0, left: 0 },
            exclusive_zone: 0,
            click_through: false,
            output: Some(output.id),
        });
        let hotspot = BarHotspotView::new()?;
        if cfg.hotspot.enabled {
            hotspot.show()?;
        }
        hotspots.push(hotspot);

        host.prepare_window(WindowSpec {
            namespace: "meta-shell-hotedge".into(),
            layer: Layer::Overlay,
            anchors: hot_edge_anchors(&cfg.hot_edge),
            margins: Margins::default(),
            exclusive_zone: 0,
            click_through: false,
            output: Some(output.id),
        });
        let edge = HotEdgeView::new()?;
        if cfg.hot_edge.enabled {
            edge.show()?;
        }
        hot_edges.push(edge);
    }
    let _ = (he_w, he_h);

    if islands.is_empty() {
        return Ok(());
    }

    let shared = Rc::new(RefCell::new(SharedState {
        host: host.clone(),
        cfg,
        islands,
        top_bars,
        osds,
        hotspots,
        hot_edges,
        icon_cache: HashMap::new(),
        cover_key: None,
        media_bg_key: None,
        glass_path: PathBuf::new(),
        glass_stamp: None,
        osd_bg_path: PathBuf::new(),
        osd_bg_stamp: None,
        osd_bg_key: None,
        card_height: 93.555,
        clock_size: 76.95,
        cover_radius: 17.0,
        accent: [95, 176, 255, 255],
        tray_height: 0.0,
        fullscreen: false,
        bar_hidden: None,
        has_workspaces: false,
        has_tray: false,
        system: SystemView::default(),
        media: MediaView::default(),
        osd_shown: false,
        meta_held: false,
        suppress_meta: false,
        hot_shown: false,
        pointer_on_hot: false,
        pointer_on_hotspot: false,
        pointer_inside_osd: false,
        hide_at: None,
    }));

    shared.borrow_mut().apply_config();

    // Callbacks: actions use the existing workspaces control socket and popup.sock.
    {
        let rt = runtime.clone();
        shared.borrow().for_each_state(|state| {
            let rt_activate = rt.clone();
            state.on_activate_workspace(move |id, name| {
                send_control(
                    &rt_activate,
                    &serde_json::json!({
                        "action": "activate_workspace",
                        "id": id,
                        "name": name.to_string(),
                    }),
                );
            });
            let rt_focus = rt.clone();
            state.on_focus_window(move |id| {
                send_control(
                    &rt_focus,
                    &serde_json::json!({
                        "action": "focus_window",
                        "id": id.to_string(),
                    }),
                );
            });
            let rt_popup = rt.clone();
            state.on_popup_action(move |action| {
                let message = match action.as_str() {
                    "control" => "control\n",
                    "tray" => "tray\n",
                    "media" => "media\n",
                    _ => "",
                };
                if !message.is_empty() {
                    send_popup(&rt_popup, message);
                }
            });
            let shared_hide = shared.clone();
            state.on_hide_osd(move || {
                shared_hide.borrow_mut().hide_osd();
            });
            let rt_hotspot = rt.clone();
            let shared_hotspot = shared.clone();
            state.on_hotspot_clicked(move || {
                shared_hotspot.borrow_mut().hotspot_clicked(&rt_hotspot);
            });
        });
    }

    let (tx, rx) = mpsc::channel::<Update>();
    spawn_reader::<SystemView>(tx.clone(), runtime.clone(), Namespace::System);
    spawn_reader::<WorkspacesView>(tx.clone(), runtime.clone(), Namespace::Workspaces);
    spawn_reader::<MediaView>(tx.clone(), runtime.clone(), Namespace::Media);
    spawn_reader::<TrayView>(tx.clone(), runtime.clone(), Namespace::Tray);

    let timer = slint::Timer::default();
    let mut last_clock = String::new();
    let mut last_poll = Instant::now();
    let shared_ui = shared.clone();
    let runtime_ui = runtime.clone();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(33), move || {
        while let Ok(update) = rx.try_recv() {
            let mut guard = shared_ui.borrow_mut();
            match update {
                Update::System(sys) => guard.set_system(&sys),
                Update::Workspaces(ws) => guard.set_workspaces(&ws),
                Update::Media(media) => guard.set_media(&media),
                Update::Tray(tray) => guard.set_tray(&tray),
            }
        }
        let now = Instant::now();
        if now.duration_since(last_poll) >= Duration::from_millis(400) {
            last_poll = now;
            let mut guard = shared_ui.borrow_mut();
            if watcher.poll() {
                guard.cfg = watcher.config.clone();
                guard.apply_config();
            }
            guard.reload_glass_if_changed();
            guard.reload_osd_bg_if_changed();
        }
        let (osd_hover, hot_hover, spot_hover) = shared_ui.borrow().host.pointer_targets();
        {
            let mut guard = shared_ui.borrow_mut();
            guard.update_pointer_targets(&runtime_ui, osd_hover, hot_hover, spot_hover);
            guard.update_visibility(now);
            guard.refresh_osd_bg();
        }
        let now_local = Local::now();
        let clock_key = now_local.format("%H:%M:%S").to_string();
        if clock_key != last_clock {
            last_clock = clock_key;
            let time = now_local.format("%H:%M").to_string();
            shared_ui.borrow().set_clock(&time, &now_local);
        }
    });

    slint::run_event_loop_until_quit()?;
    drop(timer);
    drop(shared);
    Ok(())
}

fn send_control(runtime: &Path, payload: &serde_json::Value) {
    let path = runtime.join("workspaces.sock");
    if let Ok(mut stream) = UnixStream::connect(path) {
        let _ = stream.set_write_timeout(Some(Duration::from_millis(120)));
        let mut line = payload.to_string();
        line.push('\n');
        let _ = stream.write_all(line.as_bytes());
    }
}

fn send_popup(runtime: &Path, message: &str) {
    let path = runtime.join("popup.sock");
    if let Ok(mut stream) = UnixStream::connect(path) {
        let _ = stream.set_write_timeout(Some(Duration::from_millis(120)));
        let _ = stream.write_all(message.as_bytes());
    }
}

fn spawn_reader<T>(tx: Sender<Update>, runtime: PathBuf, namespace: Namespace)
where
    T: serde::de::DeserializeOwned + Send + 'static,
    Update: FromView<T>,
{
    let path = runtime.join(namespace.socket_file());
    let spawn = thread::Builder::new()
        .name(format!("meta-shell-{}", namespace.as_str()))
        .spawn(move || loop {
            let mut stream = match UnixStream::connect(&path) {
                Ok(s) => s,
                Err(_) => {
                    thread::sleep(Duration::from_millis(400));
                    continue;
                }
            };
            loop {
                match meta_shell_proto::read_frame(&mut stream) {
                    Ok(Some(frame)) => {
                        if frame.namespace != namespace {
                            log::warn!(
                                "{}: frame for {} on this socket, ignored",
                                namespace.as_str(),
                                frame.namespace.as_str()
                            );
                            continue;
                        }
                        match frame.decode::<T>() {
                            Ok(view) => {
                                if tx.send(Update::from_view(view)).is_err() {
                                    return;
                                }
                            }
                            Err(e) => log::warn!("{}: {e}", namespace.as_str()),
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        log::debug!("{}: read frame: {e}", namespace.as_str());
                        break;
                    }
                }
            }
            thread::sleep(Duration::from_millis(150));
        });
    if let Err(e) = spawn {
        log::error!("cannot start reader for {}: {e}", namespace.as_str());
    }
}

trait FromView<T> {
    fn from_view(view: T) -> Self;
}

impl FromView<SystemView> for Update {
    fn from_view(view: SystemView) -> Self {
        Update::System(view)
    }
}
impl FromView<WorkspacesView> for Update {
    fn from_view(view: WorkspacesView) -> Self {
        Update::Workspaces(view)
    }
}
impl FromView<MediaView> for Update {
    fn from_view(view: MediaView) -> Self {
        Update::Media(view)
    }
}
impl FromView<TrayView> for Update {
    fn from_view(view: TrayView) -> Self {
        Update::Tray(view)
    }
}

fn cached_icon(cache: &mut HashMap<String, (bool, Image)>, path: Option<&str>) -> (bool, Image) {
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        return (false, Image::default());
    };
    if let Some(hit) = cache.get(path) {
        return hit.clone();
    }
    let entry = match load_image(path) {
        Some(img) => (true, img),
        None => (false, Image::default()),
    };
    if cache.len() > 256 {
        cache.clear();
    }
    cache.insert(path.to_string(), entry.clone());
    entry
}
