//! Bitmap generation for configurable glass assets: the notch-shaped glass island
//! background and the rounded palette-gradient media capsule.

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::f32::consts::PI;

fn make_image(pixels: &[u8], w: u32, h: u32) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    buffer.make_mut_bytes().copy_from_slice(pixels);
    Image::from_rgba8(buffer)
}

pub fn load_image(path: &str) -> Option<Image> {
    let decoded = image::open(path).ok()?.to_rgba8();
    let (w, h) = decoded.dimensions();
    if w == 0 || h == 0 || w > 2048 || h > 2048 {
        return None;
    }
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    buffer.make_mut_bytes().copy_from_slice(decoded.as_raw());
    Some(Image::from_rgba8(buffer))
}

pub fn load_image_rounded(path: &str, radius_logical: f32, display_logical: f32) -> Option<Image> {
    let mut decoded = image::open(path).ok()?.to_rgba8();
    let (w, h) = decoded.dimensions();
    if w == 0 || h == 0 || w > 2048 || h > 2048 {
        return None;
    }
    let r = radius_logical * w as f32 / display_logical;
    let (wf, hf) = (w as f32, h as f32);
    for y in 0..h {
        for x in 0..w {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let cx = if px < r { r } else if px > wf - r { wf - r } else { px };
            let cy = if py < r { r } else if py > hf - r { hf - r } else { py };
            let dx = px - cx;
            let dy = py - cy;
            if dx == 0.0 && dy == 0.0 {
                continue;
            }
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > r - 0.5 {
                let cover = (r + 0.5 - dist).clamp(0.0, 1.0);
                let alpha = decoded.get_pixel(x, y)[3] as f32 * cover;
                decoded.get_pixel_mut(x, y)[3] = alpha.round() as u8;
            }
        }
    }
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    buffer.make_mut_bytes().copy_from_slice(decoded.as_raw());
    Some(Image::from_rgba8(buffer))
}

fn inside_notch(x: f32, y: f32, w: f32, h: f32, rt: f32, rb: f32) -> bool {
    if x < 0.0 || y < 0.0 || x > w || y > h {
        return false;
    }
    if y < rt {
        let dy = rt - y;
        let xb = (rt * rt - dy * dy).max(0.0).sqrt();
        x >= xb && x <= w - xb
    } else if y <= h - rb {
        x >= rt && x <= w - rt
    } else if x < rt || x > w - rt {
        false
    } else {
        let cy = y - (h - rb);
        let cx = x.clamp(rt + rb, w - rt - rb);
        let dx = x - cx;
        dx * dx + cy * cy <= rb * rb
    }
}

fn notch_coverage(x: f32, y: f32, w: f32, h: f32, rt: f32, rb: f32) -> f32 {
    let mut hit = 0;
    for sy in 0..3 {
        for sx in 0..3 {
            let px = x + (sx as f32 + 0.5) / 3.0 - 0.5;
            let py = y + (sy as f32 + 0.5) / 3.0 - 0.5;
            if inside_notch(px, py, w, h, rt, rb) {
                hit += 1;
            }
        }
    }
    hit as f32 / 9.0
}

fn notch_inset_coverage(x: f32, y: f32, w: f32, h: f32, rt: f32, rb: f32, inset: f32) -> f32 {
    let samples = [
        (0.0, 0.0),
        (inset, 0.0),
        (-inset, 0.0),
        (0.0, inset),
        (0.0, -inset),
        (inset * 0.7, inset * 0.7),
        (-inset * 0.7, inset * 0.7),
        (inset * 0.7, -inset * 0.7),
        (-inset * 0.7, -inset * 0.7),
    ];
    let mut ok = 0;
    for (dx, dy) in samples {
        if inside_notch(x + dx, y + dy, w, h, rt, rb) {
            ok += 1;
        }
    }
    ok as f32 / samples.len() as f32
}

fn box_blur(mask: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    let mut tmp = vec![0.0f32; w * h];
    let norm = (2 * radius + 1) as f32;
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0;
            for d in 0..=2 * radius {
                let xx = (x + d).saturating_sub(radius).min(w - 1);
                sum += mask[y * w + xx];
            }
            tmp[y * w + x] = sum / norm;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0;
            for d in 0..=2 * radius {
                let yy = (y + d).saturating_sub(radius).min(h - 1);
                sum += tmp[yy * w + x];
            }
            out[y * w + x] = sum / norm;
        }
    }
    out
}

/// Renders the glass notch (reverse rounded top corners merging into the screen top,
/// normal rounded bottom corners) as an RGBA bitmap at 2x resolution.
pub fn notch_rgba_pixels(
    width: f32,
    height: f32,
    radius_top: f32,
    radius_bottom: f32,
    stroke_color: [u8; 4],
) -> (Vec<u8>, usize, usize) {
    let scale = 2.0f32;
    let pw = ((width * scale).ceil() as usize).max(8);
    let ph = ((height * scale).ceil() as usize).max(8);
    let mut mask = vec![0.0f32; pw * ph];
    for y in 0..ph {
        for x in 0..pw {
            let lx = (x as f32 + 0.5) / scale;
            let ly = (y as f32 + 0.5) / scale;
            mask[y * pw + x] = notch_coverage(lx, ly, width, height, radius_top, radius_bottom);
        }
    }
    // soft shadow: shift down, blur.
    let shadow_offset = (2.0 * scale) as usize;
    let mut shifted = vec![0.0f32; pw * ph];
    for y in shadow_offset..ph {
        for x in 0..pw {
            shifted[y * pw + x] = mask[(y - shadow_offset) * pw + x];
        }
    }
    let shadow = box_blur(&box_blur(&shifted, pw, ph, (2.5 * scale) as usize), pw, ph, (1.5 * scale) as usize);

    let mut out = vec![0u8; pw * ph * 4];
    for y in 0..ph {
        for x in 0..pw {
            let lx = (x as f32 + 0.5) / scale;
            let ly = (y as f32 + 0.5) / scale;
            let m = mask[y * pw + x];
            let inner = if m > 0.0 {
                notch_inset_coverage(lx, ly, width, height, radius_top, radius_bottom, 0.75)
            } else {
                0.0
            };
            let border = (m * (1.0 - inner)).clamp(0.0, 1.0);
            let shadow_a = shadow[y * pw + x] * 0.38;
            // Glass fill: dark with a soft white highlight near the top.
            let t = (ly / height.max(1.0)).clamp(0.0, 1.0);
            let highlight = (1.0 - t / 0.38).clamp(0.0, 1.0).powf(1.5) * 0.16;
            let base = [18.0f32, 19.0, 24.0];
            let mut fill = [0.0f32; 3];
            for c in 0..3 {
                fill[c] = base[c] * (1.0 - highlight) + 255.0 * highlight;
            }
            let fill_a = 0.88 + 0.06 * t;
            // Composite: shadow -> fill -> stroke.
            let mut alpha = shadow_a;
            let mut rgb = [0.0f32; 3];
            // fill over shadow
            let a_fill = m * fill_a;
            let out_a = a_fill + alpha * (1.0 - a_fill);
            if out_a > 0.0 {
                for c in 0..3 {
                    rgb[c] = (fill[c] * a_fill + rgb[c] * alpha * (1.0 - a_fill)) / out_a;
                }
            }
            alpha = out_a;
            let a_border = border * (stroke_color[3] as f32 / 255.0);
            let out_a2 = a_border + alpha * (1.0 - a_border);
            if out_a2 > 0.0 {
                for c in 0..3 {
                    rgb[c] = (stroke_color[c] as f32 * a_border + rgb[c] * alpha * (1.0 - a_border)) / out_a2;
                }
            }
            alpha = out_a2;
            let i = (y * pw + x) * 4;
            out[i] = rgb[0].round().clamp(0.0, 255.0) as u8;
            out[i + 1] = rgb[1].round().clamp(0.0, 255.0) as u8;
            out[i + 2] = rgb[2].round().clamp(0.0, 255.0) as u8;
            out[i + 3] = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    (out, pw, ph)
}

/// Renders the glass notch to a Slint image.
pub fn render_notch_image(
    width: f32,
    height: f32,
    radius_top: f32,
    radius_bottom: f32,
    stroke_color: [u8; 4],
) -> Image {
    let (pixels, pw, ph) = notch_rgba_pixels(width, height, radius_top, radius_bottom, stroke_color);
    make_image(&pixels, pw as u32, ph as u32)
}

/// Writes the rendered notch as a PNG so users can inspect/replace it.
pub fn write_notch_png(
    path: &str,
    width: f32,
    height: f32,
    radius_top: f32,
    radius_bottom: f32,
    stroke_color: [u8; 4],
) -> Result<(), String> {
    let (pixels, pw, ph) = notch_rgba_pixels(width, height, radius_top, radius_bottom, stroke_color);
    let rgba = image::RgbaImage::from_raw(pw as u32, ph as u32, pixels)
        .ok_or_else(|| "notch image buffer mismatch".to_string())?;
    rgba.save(path).map_err(|e| e.to_string())
}

/// Rounded palette-gradient background for the media capsule.
#[allow(clippy::too_many_arguments)]
pub fn render_media_bg(
    width: f32,
    height: f32,
    radius: f32,
    color_a: [f32; 3],
    color_b: [f32; 3],
    angle_deg: f32,
    opacity: f32,
) -> Image {
    let scale = 2.0f32;
    let pw = ((width * scale).ceil() as usize).max(8);
    let ph = ((height * scale).ceil() as usize).max(8);
    let r = radius * scale;
    let angle = angle_deg.to_radians();
    let dir = (angle.sin(), -angle.cos()); // CSS linear-gradient direction
    let corners = [(0.0, 0.0), (pw as f32, 0.0), (0.0, ph as f32), (pw as f32, ph as f32)];
    let mut tmin = f32::INFINITY;
    let mut tmax = f32::NEG_INFINITY;
    for (cx, cy) in corners {
        let t = cx * dir.0 + cy * dir.1;
        tmin = tmin.min(t);
        tmax = tmax.max(t);
    }
    let span = (tmax - tmin).max(1.0);
    let mut out = vec![0u8; pw * ph * 4];
    for y in 0..ph {
        for x in 0..pw {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            // rounded rect coverage at 2x2 subsamples
            let mut cov = 0.0f32;
            for sy in 0..2 {
                for sx in 0..2 {
                    let qx = x as f32 + (sx as f32 + 0.5) * 0.5;
                    let qy = y as f32 + (sy as f32 + 0.5) * 0.5;
                    let cx = qx.clamp(r, pw as f32 - r);
                    let cy = qy.clamp(r, ph as f32 - r);
                    let dx = qx - cx;
                    let dy = qy - cy;
                    if dx * dx + dy * dy <= r * r {
                        cov += 0.25;
                    }
                }
            }
            if cov <= 0.0 {
                continue;
            }
            let t = ((px * dir.0 + py * dir.1 - tmin) / span).clamp(0.0, 1.0);
            let i = (y * pw + x) * 4;
            for c in 0..3 {
                out[i + c] = (color_a[c] + (color_b[c] - color_a[c]) * t).round().clamp(0.0, 255.0) as u8;
            }
            out[i + 3] = (cov * opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    let _ = PI;
    make_image(&out, pw as u32, ph as u32)
}

/// Distance from the center to the rounded-square boundary of diameter `d`
/// along the ray at `angle_deg` (0 = up, clockwise).
fn rounded_square_boundary(d: f32, angle_deg: f32, corner_radius: f32) -> f32 {
    let half = d * 0.5;
    let radius = corner_radius.max(0.0).min(half);
    let inner = half - radius;
    let theta = angle_deg.to_radians();
    let (dx, dy) = (theta.sin(), -theta.cos());
    let mut lo = 0.0f32;
    let mut hi = half * 1.5;
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        let px = dx * mid;
        let py = dy * mid;
        let qx = px.abs() - inner;
        let qy = py.abs() - inner;
        let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
        let inside = qx.max(qy).min(0.0);
        let sdf = outside + inside - radius;
        if sdf < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

fn ray_point(cx: f32, cy: f32, angle_deg: f32, distance: f32) -> (f32, f32) {
    let theta = angle_deg.to_radians();
    (cx + theta.sin() * distance, cy - theta.cos() * distance)
}

/// Anti-aliased round-capped line segment composited (premultiplied) into `buf`.
fn draw_segment(
    buf: &mut [[f32; 4]],
    size: usize,
    p1: (f32, f32),
    p2: (f32, f32),
    width: f32,
    color: [u8; 4],
) {
    let radius = width * 0.5;
    let min_x = ((p1.0.min(p2.0)) - radius - 1.0).floor().max(0.0) as usize;
    let max_x = ((p1.0.max(p2.0)) + radius + 1.0).ceil().min(size as f32) as usize;
    let min_y = ((p1.1.min(p2.1)) - radius - 1.0).floor().max(0.0) as usize;
    let max_y = ((p1.1.max(p2.1)) + radius + 1.0).ceil().min(size as f32) as usize;
    let dx = p2.0 - p1.0;
    let dy = p2.1 - p1.1;
    let len2 = dx * dx + dy * dy;
    let color_alpha = color[3] as f32 / 255.0;
    for y in min_y..max_y {
        for x in min_x..max_x {
            let qx = x as f32 + 0.5;
            let qy = y as f32 + 0.5;
            let t = if len2 > 1e-6 {
                (((qx - p1.0) * dx + (qy - p1.1) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cx = p1.0 + dx * t;
            let cy = p1.1 + dy * t;
            let dist = ((qx - cx).powi(2) + (qy - cy).powi(2)).sqrt();
            let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
            let sa = cov * color_alpha;
            if sa <= 0.0 {
                continue;
            }
            let i = y * size + x;
            let dst = &mut buf[i];
            let sr = color[0] as f32 / 255.0 * sa;
            let sg = color[1] as f32 / 255.0 * sa;
            let sb = color[2] as f32 / 255.0 * sa;
            let keep = 1.0 - sa;
            dst[0] = sr + dst[0] * keep;
            dst[1] = sg + dst[1] * keep;
            dst[2] = sb + dst[2] * keep;
            dst[3] = sa + dst[3] * keep;
        }
    }
}

/// Rasterizes the analog clock face (12 edge ticks + hour/minute/second hands) at 2x.
/// Angles are clock angles in degrees (0 = 12 o'clock, clockwise).
pub fn render_clock_face(
    d: f32,
    corner_radius: f32,
    hour_angle: f32,
    minute_angle: f32,
    second_angle: f32,
    accent: [u8; 4],
) -> Image {
    let scale = 2.0f32;
    let size = ((d * scale).ceil() as usize).max(16);
    let mut buf = vec![[0.0f32; 4]; size * size];
    let center = size as f32 * 0.5;

    let tick_width = d * 0.020 * scale;
    let tick_len = d * 0.056;
    let tick_inset = d * 0.020 * 0.5 + d * 0.004;
    for hour in 0..12 {
        let angle = hour as f32 * 30.0;
        let outer = (rounded_square_boundary(d, angle, corner_radius) - tick_inset).max(0.0);
        let inner = (outer - tick_len).max(0.0);
        let (x1, y1) = ray_point(center, center, angle, outer * scale);
        let (x2, y2) = ray_point(center, center, angle, inner * scale);
        draw_segment(&mut buf, size, (x1, y1), (x2, y2), tick_width, [255, 255, 255, 200]);
    }

    let hand = |buf: &mut Vec<[f32; 4]>, angle: f32, len_frac: f32, width_frac: f32, color: [u8; 4]| {
        let (ex, ey) = ray_point(center, center, angle, d * len_frac * scale);
        draw_segment(buf, size, (center, center), (ex, ey), d * width_frac * scale, color);
    };
    hand(&mut buf, hour_angle, 0.2400, 0.0360, [255, 255, 255, 240]);
    hand(&mut buf, minute_angle, 0.3600, 0.0270, [255, 255, 255, 232]);
    hand(&mut buf, second_angle, 0.4150, 0.0140, accent);

    let mut out = vec![0u8; size * size * 4];
    for (i, px) in buf.iter().enumerate() {
        let a = px[3];
        if a <= 0.0 {
            continue;
        }
        for c in 0..3 {
            out[i * 4 + c] = (px[c] / a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        out[i * 4 + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    make_image(&out, size as u32, size as u32)
}

/// Writes the default OSD capsule background material: deep graphite glass with a
/// cool top-left glow, soft top sheen and fine grain. It is masked to the capsule shape
/// at runtime by `render_osd_bg_rounded`.
pub fn write_osd_bg_png(path: &str) -> Result<(), String> {
    let w = 1024usize;
    let h = 188usize;
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let t = y as f32 / (h - 1) as f32;
        let top = [58.0f32, 59.0, 64.0];
        let bottom = [31.0f32, 32.0, 36.0];
        let mut base = [0.0f32; 3];
        for c in 0..3 {
            base[c] = top[c] + (bottom[c] - top[c]) * t;
        }
        for x in 0..w {
            let u = x as f32 / (w - 1) as f32;
            // Soft cool glow near the upper-left / top center.
            let gx = (u - 0.32) / 0.52;
            let gy = t / 0.46;
            let glow = (-(gx * gx + gy * gy)).exp() * 0.30;
            let mut rgb = base;
            rgb[0] += 26.0 * glow;
            rgb[1] += 30.0 * glow;
            rgb[2] += 40.0 * glow;
            // Top inner highlight + thin bright rim.
            let sheen = (1.0 - t / 0.34).clamp(0.0, 1.0).powf(1.8) * 0.085
                + (1.0 - t / 0.035).clamp(0.0, 1.0) * 0.11;
            for c in 0..3 {
                rgb[c] = rgb[c] * (1.0 - sheen) + 255.0 * sheen;
            }
            // Very subtle deterministic grain to avoid banding.
            let mut n = (x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263)) as u32;
            n ^= n >> 13;
            n = n.wrapping_mul(1274126177);
            let grain = ((n >> 24) as f32 / 255.0 - 0.5) * 3.0;
            let alpha = (0.50 + 0.25 * t + sheen * 0.12).clamp(0.0, 1.0);
            let i = (y * w + x) * 4;
            out[i] = (rgb[0] + grain).round().clamp(0.0, 255.0) as u8;
            out[i + 1] = (rgb[1] + grain).round().clamp(0.0, 255.0) as u8;
            out[i + 2] = (rgb[2] + grain).round().clamp(0.0, 255.0) as u8;
            out[i + 3] = (alpha * 255.0).round() as u8;
        }
    }
    let rgba = image::RgbaImage::from_raw(w as u32, h as u32, out)
        .ok_or_else(|| "osd background buffer mismatch".to_string())?;
    rgba.save(path).map_err(|e| e.to_string())
}

/// Loads the user OSD background image and stretches it to the exact 2x card size,
/// masking it to the capsule's rounded outline with transparent corners (the Slint
/// software renderer does not support rounded clipping).
pub fn render_osd_bg_rounded(
    path: &str,
    width: f32,
    height: f32,
    radius: f32,
) -> Option<Image> {
    let src = image::open(path).ok()?.to_rgba8();
    let scale = 2.0f32;
    let pw = ((width * scale).round() as u32).max(2);
    let ph = ((height * scale).round() as u32).max(2);
    let resized = image::imageops::resize(&src, pw, ph, image::imageops::FilterType::Triangle);
    let mut out = resized.into_raw();
    let wf = pw as f32;
    let hf = ph as f32;
    let r = (radius * scale).clamp(0.0, wf.min(hf) * 0.5);
    let half_w = wf * 0.5;
    let half_h = hf * 0.5;
    for y in 0..ph {
        for x in 0..pw {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let qx = (px - half_w).abs() - (half_w - r);
            let qy = (py - half_h).abs() - (half_h - r);
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            let inside = qx.max(qy).min(0.0);
            let sdf = outside + inside - r;
            let cov = (0.5 - sdf).clamp(0.0, 1.0);
            let i = ((y * pw + x) * 4) as usize;
            out[i + 3] = (out[i + 3] as f32 * cov).round().clamp(0.0, 255.0) as u8;
        }
    }
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(pw, ph);
    buffer.make_mut_bytes().copy_from_slice(&out);
    Some(Image::from_rgba8(buffer))
}
