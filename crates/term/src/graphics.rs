//! Embedded image & animated GIF support (iTerm2 OSC 1337, Kitty APC G, and local image loading).

use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use base64::Engine;
use flate2::read::ZlibDecoder;
use gpui::{Image, ImageFormat, RenderImage, SvgRenderer};

/// Parsed graphics command intercepted from the PTY byte stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphicsCommand {
    /// iTerm2 inline image protocol: `ESC ] 1337 ; File=<params>:<base64> (BEL | ST)`
    Iterm2Inline {
        params: HashMap<String, String>,
        data: Vec<u8>,
    },
    /// Kitty graphics protocol chunk: `ESC _ G <params>;<base64> ESC \`
    KittyChunk {
        params: HashMap<String, String>,
        payload: Vec<u8>,
    },
}

/// Active inline image or animated GIF anchored to a line in the terminal grid.
#[derive(Clone)]
pub struct InlineImagePlacement {
    pub id: u64,
    pub kitty_id: Option<u32>,
    pub anchor_abs_line: usize,
    pub col: usize,
    pub width_cols: usize,
    pub height_rows: usize,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub preserve_aspect_ratio: bool,
    pub render_image: Arc<RenderImage>,
    pub frame_delays_ms: Vec<u64>,
    pub total_duration_ms: u64,
    pub started_at: Instant,
}

impl InlineImagePlacement {
    /// Select which animation frame should be displayed at `now`.
    pub fn current_frame_index(&self, now: Instant) -> usize {
        frame_index_at(
            &self.frame_delays_ms,
            self.total_duration_ms,
            self.started_at,
            now,
        )
    }

    /// Time until the next animation frame transition, or `None` for static images.
    pub fn next_frame_wait(&self, now: Instant) -> Option<Duration> {
        next_frame_wait_at(
            &self.frame_delays_ms,
            self.total_duration_ms,
            self.started_at,
            now,
        )
    }
}

/// Compute clamped per-frame delays (minimum 20ms per frame) and total cycle duration.
pub fn compute_frame_schedule(image: &RenderImage) -> (Vec<u64>, u64) {
    let count = image.frame_count().max(1);
    let mut delays = Vec::with_capacity(count);
    let mut total = 0u64;
    for i in 0..count {
        let raw_ms = Duration::from(image.delay(i)).as_millis() as u64;
        let clamped = raw_ms.max(20);
        delays.push(clamped);
        total = total.saturating_add(clamped);
    }
    (delays, total.max(20))
}

pub fn frame_index_at(
    frame_delays_ms: &[u64],
    total_duration_ms: u64,
    started_at: Instant,
    now: Instant,
) -> usize {
    if frame_delays_ms.len() <= 1 || total_duration_ms == 0 {
        return 0;
    }
    let elapsed_ms =
        (now.saturating_duration_since(started_at).as_millis() as u64) % total_duration_ms;
    let mut acc = 0u64;
    for (idx, &delay) in frame_delays_ms.iter().enumerate() {
        acc += delay;
        if elapsed_ms < acc {
            return idx;
        }
    }
    0
}

pub fn next_frame_wait_at(
    frame_delays_ms: &[u64],
    total_duration_ms: u64,
    started_at: Instant,
    now: Instant,
) -> Option<Duration> {
    if frame_delays_ms.len() <= 1 || total_duration_ms == 0 {
        return None;
    }
    let elapsed_ms =
        (now.saturating_duration_since(started_at).as_millis() as u64) % total_duration_ms;
    let mut acc = 0u64;
    for &delay in frame_delays_ms {
        acc += delay;
        if elapsed_ms < acc {
            let rem = (acc - elapsed_ms).clamp(16, 2000);
            return Some(Duration::from_millis(rem));
        }
    }
    Some(Duration::from_millis(20))
}

/// Sniff image format from raw bytes.
pub fn sniff_image_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(ImageFormat::Png);
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.starts_with(b"BM") {
        return Some(ImageFormat::Bmp);
    }
    if bytes.starts_with(b"II*\x00") || bytes.starts_with(b"MM\x00*") {
        return Some(ImageFormat::Tiff);
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Some(ImageFormat::Ico);
    }
    let trimmed_start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let head = &bytes[trimmed_start..];
    if head.starts_with(b"<svg") || head.starts_with(b"<?xml") {
        return Some(ImageFormat::Svg);
    }
    None
}

/// Decode an encoded image or animated GIF into a GPUI `RenderImage`.
pub fn decode_encoded_image(
    bytes: &[u8],
    svg_renderer: Option<SvgRenderer>,
) -> Result<Arc<RenderImage>> {
    let format = sniff_image_format(bytes)
        .ok_or_else(|| anyhow!("unrecognized image format ({} bytes)", bytes.len()))?;
    if format == ImageFormat::Svg {
        let renderer = svg_renderer.ok_or_else(|| anyhow!("SVG renderer unavailable"))?;
        return renderer.render_single_frame(bytes, 1.0).map_err(Into::into);
    }
    // Use GPUI's Image::to_image_data via a fallback dummy SvgRenderer? No — for non-SVG,
    // decode directly using `gpui::Image`? Wait: `Image::to_image_data` requires `SvgRenderer` by value!
    // If `svg_renderer` is Some(r), call `Image::from_bytes(format, ...).to_image_data(r)`.
    // If `None` (unit tests), decode raster formats directly with `image` crate!
    if let Some(renderer) = svg_renderer {
        return Image::from_bytes(format, bytes.to_vec())
            .to_image_data(renderer)
            .context("decoding encoded image bytes");
    }
    decode_raster_fallback(bytes, format)
}

fn decode_raster_fallback(bytes: &[u8], format: ImageFormat) -> Result<Arc<RenderImage>> {
    use image::AnimationDecoder;
    use std::io::Cursor;

    let frames: Vec<image::Frame> = match format {
        ImageFormat::Gif => {
            let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))?;
            decoder
                .into_frames()
                .collect_frames()?
                .into_iter()
                .map(|mut f| {
                    for px in f.buffer_mut().pixels_mut() {
                        px.0.swap(0, 2);
                    }
                    f
                })
                .collect()
        }
        _ => {
            let img_fmt = match format {
                ImageFormat::Png => image::ImageFormat::Png,
                ImageFormat::Jpeg => image::ImageFormat::Jpeg,
                ImageFormat::Webp => image::ImageFormat::WebP,
                ImageFormat::Bmp => image::ImageFormat::Bmp,
                ImageFormat::Tiff => image::ImageFormat::Tiff,
                ImageFormat::Ico => image::ImageFormat::Ico,
                _ => return Err(anyhow!("unsupported raster format in fallback decoder")),
            };
            let mut rgba = image::load_from_memory_with_format(bytes, img_fmt)?.into_rgba8();
            for px in rgba.pixels_mut() {
                px.0.swap(0, 2);
            }
            vec![image::Frame::new(rgba)]
        }
    };
    Ok(Arc::new(RenderImage::new(frames)))
}

/// Load and decode an image or animated GIF from a local file path.
pub fn load_image_from_path(
    path: &Path,
    svg_renderer: Option<SvgRenderer>,
) -> Result<Arc<RenderImage>> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    decode_encoded_image(&bytes, svg_renderer)
}

const MAX_IMAGE_DIM: u32 = 16_384;
const MAX_KITTY_PAYLOAD_BYTES: usize = 32 * 1024 * 1024;
const MAX_DECODED_IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// Convert raw RGB (`f=24`) or RGBA (`f=32`) pixel buffers to a BGRA `RenderImage`.
pub fn decode_raw_rgba_or_rgb(
    bytes: &[u8],
    width: u32,
    height: u32,
    is_rgba: bool,
) -> Result<Arc<RenderImage>> {
    if width == 0 || height == 0 || width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
        return Err(anyhow!("invalid raw image dimensions {width}x{height}"));
    }
    let pixel_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| anyhow!("image dimensions overflow"))?;
    let bpp = if is_rgba { 4 } else { 3 };
    let expected = pixel_count
        .checked_mul(bpp)
        .ok_or_else(|| anyhow!("image byte size overflow"))?;
    let bgra_bytes = pixel_count
        .checked_mul(4)
        .filter(|&n| n <= MAX_DECODED_IMAGE_BYTES)
        .ok_or_else(|| anyhow!("raw image exceeds maximum size"))?;
    if bytes.len() < expected {
        return Err(anyhow!(
            "truncated raw image payload: expected {expected} bytes, got {}",
            bytes.len()
        ));
    }

    let mut bgra = Vec::with_capacity(bgra_bytes);
    if is_rgba {
        for px in bytes[..expected].as_chunks::<4>().0 {
            bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    } else {
        for px in bytes[..expected].as_chunks::<3>().0 {
            bgra.extend_from_slice(&[px[2], px[1], px[0], 0xff]);
        }
    }
    let buf = image::RgbaImage::from_raw(width, height, bgra)
        .ok_or_else(|| anyhow!("failed to build RgbaImage buffer"))?;
    let frame = image::Frame::new(buf);
    Ok(Arc::new(RenderImage::new(vec![frame])))
}

/// Check if a file path has an image/GIF extension we can embed inline.
pub fn is_supported_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "gif" | "png" | "jpg" | "jpeg" | "webp" | "bmp" | "svg"
            )
        })
}

/// Parse iTerm2 `width`/`height` dimension spec into terminal cells.
pub fn resolve_iterm2_dimensions(
    params: &HashMap<String, String>,
    pixel_w: u32,
    pixel_h: u32,
    term_cols: usize,
    term_rows: usize,
    cell_w: u16,
    cell_h: u16,
) -> (usize, usize) {
    let cw = (cell_w as f32).max(6.0);
    let ch = (cell_h as f32).max(8.0);
    let pw = (pixel_w as f32).max(1.0);
    let ph = (pixel_h as f32).max(1.0);
    let term_cols = term_cols.max(2);
    let term_rows = term_rows.max(2);

    let parse_spec = |spec: Option<&str>, axis_cells: usize, cell_px: f32| -> Option<f32> {
        let s = spec?.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("auto") {
            return None;
        }
        if let Some(px_str) = s.strip_suffix("px") {
            return px_str
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|p| (p / cell_px).max(1.0));
        }
        if let Some(pct_str) = s.strip_suffix('%') {
            return pct_str
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|pct| (axis_cells as f32 * (pct / 100.0)).max(1.0));
        }
        s.parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|c| c.max(1.0))
    };

    let w_req = parse_spec(params.get("width").map(String::as_str), term_cols, cw);
    let h_req = parse_spec(params.get("height").map(String::as_str), term_rows, ch);

    let natural_cols = (pw / cw).ceil().max(1.0);
    let natural_rows = (ph / ch).ceil().max(1.0);

    let (mut cols_f, mut rows_f) = match (w_req, h_req) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => {
            let px_target_w = w * cw;
            let px_target_h = px_target_w * (ph / pw);
            (w, (px_target_h / ch).ceil().max(1.0))
        }
        (None, Some(h)) => {
            let px_target_h = h * ch;
            let px_target_w = px_target_h * (pw / ph);
            ((px_target_w / cw).ceil().max(1.0), h)
        }
        (None, None) => (natural_cols, natural_rows),
    };

    let max_cols = term_cols as f32;
    let max_rows = (term_rows.saturating_sub(1)).clamp(4, 28) as f32;

    if cols_f > max_cols {
        let scale = max_cols / cols_f;
        cols_f = max_cols;
        if h_req.is_none() {
            rows_f = (rows_f * scale).ceil().max(1.0);
        }
    }
    if rows_f > max_rows && h_req.is_none() {
        let scale = max_rows / rows_f;
        rows_f = max_rows;
        if w_req.is_none() {
            cols_f = (cols_f * scale).ceil().max(1.0);
        }
    }

    (
        (cols_f.round() as usize).clamp(1, term_cols),
        (rows_f.round() as usize).clamp(1, term_rows.max(28)),
    )
}

/// Completed Kitty graphics action ready for execution by `Terminal`.
pub enum KittyAction {
    Place {
        kitty_id: Option<u32>,
        image: Arc<RenderImage>,
        cols: Option<usize>,
        rows: Option<usize>,
        move_cursor: bool,
        query_response: Option<Vec<u8>>,
    },
    DeleteAll,
    DeleteById(u32),
    QueryOk(Vec<u8>),
}

/// Buffers multi-chunk Kitty Graphics Protocol transmissions and caches transmitted images by id.
#[derive(Default)]
pub struct KittyAssembler {
    pending_params: Option<HashMap<String, String>>,
    pending_payload: Vec<u8>,
    stored_images: HashMap<u32, Arc<RenderImage>>,
    stored_order: VecDeque<u32>,
    next_synthetic_id: u32,
}

impl KittyAssembler {
    pub fn new() -> Self {
        Self {
            pending_params: None,
            pending_payload: Vec::new(),
            stored_images: HashMap::new(),
            stored_order: VecDeque::new(),
            next_synthetic_id: 1,
        }
    }

    pub fn feed(
        &mut self,
        params: HashMap<String, String>,
        payload: Vec<u8>,
        svg_renderer: Option<SvgRenderer>,
    ) -> Result<Option<KittyAction>> {
        let is_more = params.get("m").is_some_and(|v| v == "1");
        if self.pending_params.is_none() {
            if is_more {
                if payload.len() > MAX_KITTY_PAYLOAD_BYTES {
                    return Err(anyhow!("kitty chunked payload exceeds max size"));
                }
                self.pending_params = Some(params);
                self.pending_payload = payload;
                return Ok(None);
            }
            return self.finish_command(params, payload, svg_renderer);
        }

        // Control commands (query/delete) shouldn't be swallowed into a pending chunk stream.
        if let Some(act) = params.get("a").map(String::as_str)
            && matches!(act, "q" | "d")
        {
            return self.finish_command(params, payload, svg_renderer);
        }

        if self.pending_payload.len().saturating_add(payload.len()) > MAX_KITTY_PAYLOAD_BYTES {
            self.pending_params = None;
            self.pending_payload = Vec::new();
            return Err(anyhow!("kitty chunked payload exceeds max size"));
        }
        self.pending_payload.extend_from_slice(&payload);
        if is_more {
            return Ok(None);
        }
        let first_params = self.pending_params.take().unwrap_or_default();
        let full_payload = std::mem::take(&mut self.pending_payload);
        self.finish_command(first_params, full_payload, svg_renderer)
    }

    fn finish_command(
        &mut self,
        params: HashMap<String, String>,
        payload: Vec<u8>,
        svg_renderer: Option<SvgRenderer>,
    ) -> Result<Option<KittyAction>> {
        let action = params.get("a").map(String::as_str).unwrap_or("t");
        let quiet = params
            .get("q")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(0);
        let id = params.get("i").and_then(|v| v.parse::<u32>().ok());

        let query_response = (quiet == 0).then(|| {
            if let Some(i) = id {
                format!("\x1b_Gi={i};OK\x1b\\").into_bytes()
            } else {
                b"\x1b_G;OK\x1b\\".to_vec()
            }
        });

        match action {
            "q" => {
                // Query support: reply OK without storing/displaying.
                return Ok(Some(KittyAction::QueryOk(
                    query_response.unwrap_or_else(|| b"\x1b_G;OK\x1b\\".to_vec()),
                )));
            }
            "d" => {
                let d_mode = params.get("d").map(String::as_str).unwrap_or("a");
                match d_mode {
                    "i" | "I" => {
                        if let Some(target_id) = id {
                            self.stored_images.remove(&target_id);
                            self.stored_order.retain(|&eid| eid != target_id);
                            return Ok(Some(KittyAction::DeleteById(target_id)));
                        }
                    }
                    _ => {
                        self.stored_images.clear();
                        self.stored_order.clear();
                        return Ok(Some(KittyAction::DeleteAll));
                    }
                }
                return Ok(None);
            }
            "p" => {
                let Some(target_id) = id else {
                    return Ok(None);
                };
                let Some(image) = self.stored_images.get(&target_id).cloned() else {
                    return Ok(None);
                };
                let cols = params.get("c").and_then(|v| v.parse::<usize>().ok());
                let rows = params.get("r").and_then(|v| v.parse::<usize>().ok());
                let move_cursor = params.get("C").map(String::as_str) != Some("1");
                return Ok(Some(KittyAction::Place {
                    kitty_id: Some(target_id),
                    image,
                    cols,
                    rows,
                    move_cursor,
                    query_response,
                }));
            }
            _ => {}
        }

        // Transmit ("t") or Transmit+Display ("T")
        let decoded = decode_kitty_payload(&params, &payload)?;
        let fmt = params
            .get("f")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(32);
        let image = match fmt {
            100 => decode_encoded_image(&decoded, svg_renderer)?,
            24 | 32 => {
                let w = params
                    .get("s")
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or_else(|| anyhow!("kitty raw frame missing width (s=)"))?;
                let h = params
                    .get("v")
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or_else(|| anyhow!("kitty raw frame missing height (v=)"))?;
                decode_raw_rgba_or_rgb(&decoded, w, h, fmt == 32)?
            }
            other => return Err(anyhow!("unsupported kitty image format f={other}")),
        };

        let store_id = id.unwrap_or_else(|| {
            let sid = self.next_synthetic_id;
            self.next_synthetic_id = self.next_synthetic_id.wrapping_add(1).max(1);
            sid
        });
        if self.stored_images.contains_key(&store_id) {
            self.stored_order.retain(|&eid| eid != store_id);
        } else {
            while self.stored_images.len() >= 64 {
                if let Some(evicted_id) = self.stored_order.pop_front() {
                    self.stored_images.remove(&evicted_id);
                } else {
                    self.stored_images.clear();
                    break;
                }
            }
        }
        self.stored_images.insert(store_id, image.clone());
        self.stored_order.push_back(store_id);

        if action == "t" {
            return Ok(query_response.map(KittyAction::QueryOk));
        }

        let cols = params.get("c").and_then(|v| v.parse::<usize>().ok());
        let rows = params.get("r").and_then(|v| v.parse::<usize>().ok());
        let move_cursor = params.get("C").map(String::as_str) != Some("1");
        Ok(Some(KittyAction::Place {
            kitty_id: Some(store_id),
            image,
            cols,
            rows,
            move_cursor,
            query_response,
        }))
    }
}

fn read_bounded_file(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path)
        .with_context(|| format!("opening kitty file {}", path.display()))?;
    let meta = file
        .metadata()
        .with_context(|| format!("stat kitty file {}", path.display()))?;
    if !meta.is_file() {
        return Err(anyhow!(
            "kitty image path {} is not a regular file",
            path.display()
        ));
    }
    if meta.len() > MAX_DECODED_IMAGE_BYTES as u64 {
        return Err(anyhow!(
            "kitty image file {} exceeds maximum size ({} bytes)",
            path.display(),
            meta.len()
        ));
    }
    let mut buf = Vec::with_capacity((meta.len() as usize).min(1024 * 1024));
    file.take((MAX_DECODED_IMAGE_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .with_context(|| format!("reading kitty file {}", path.display()))?;
    if buf.len() > MAX_DECODED_IMAGE_BYTES {
        return Err(anyhow!(
            "kitty image file {} exceeds maximum size",
            path.display()
        ));
    }
    Ok(buf)
}

/// Kitty spec: only delete `t=t` temp files when they live in the temp directory
/// and carry the `tty-graphics-protocol` marker in their path.
fn is_safe_kitty_temp_file(path: &Path) -> bool {
    let Ok(canon_path) = std::fs::canonicalize(path) else {
        return false;
    };
    let Ok(canon_tmp) = std::fs::canonicalize(std::env::temp_dir()) else {
        return false;
    };
    canon_path.starts_with(&canon_tmp)
        && canon_path
            .to_string_lossy()
            .contains("tty-graphics-protocol")
}

fn decode_kitty_payload(params: &HashMap<String, String>, payload_b64: &[u8]) -> Result<Vec<u8>> {
    let raw = if payload_b64.is_empty() {
        Vec::new()
    } else if payload_b64.iter().any(|b| b.is_ascii_whitespace()) {
        let cleaned: Vec<u8> = payload_b64
            .iter()
            .copied()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        if cleaned.is_empty() {
            Vec::new()
        } else {
            base64::engine::general_purpose::STANDARD
                .decode(&cleaned)
                .context("base64-decoding kitty graphics payload")?
        }
    } else {
        base64::engine::general_purpose::STANDARD
            .decode(payload_b64)
            .context("base64-decoding kitty graphics payload")?
    };

    let medium = params.get("t").map(String::as_str).unwrap_or("d");
    let data = match medium {
        "d" => raw,
        "f" => {
            let path_str = String::from_utf8(raw).context("kitty file path is not UTF-8")?;
            read_bounded_file(Path::new(path_str.trim()))?
        }
        "t" => {
            let path_str = String::from_utf8(raw).context("kitty temp path is not UTF-8")?;
            let path = Path::new(path_str.trim());
            let bytes = read_bounded_file(path);
            if is_safe_kitty_temp_file(path) {
                let _ = std::fs::remove_file(path);
            }
            bytes?
        }
        other => return Err(anyhow!("unsupported kitty transmission medium t={other}")),
    };

    if params.get("o").map(String::as_str) == Some("z") {
        let decoder = ZlibDecoder::new(&data[..]);
        let mut out = Vec::new();
        decoder
            .take((MAX_DECODED_IMAGE_BYTES + 1) as u64)
            .read_to_end(&mut out)
            .context("zlib-decompressing kitty graphics payload")?;
        if out.len() > MAX_DECODED_IMAGE_BYTES {
            return Err(anyhow!(
                "decompressed kitty graphics payload exceeds maximum size"
            ));
        }
        Ok(out)
    } else {
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_raw_rgba_and_rgb_to_bgra() {
        // 1x1 red RGBA: [255, 0, 0, 128] -> BGRA [0, 0, 255, 128]
        let img = decode_raw_rgba_or_rgb(&[255, 10, 20, 128], 1, 1, true).unwrap();
        assert_eq!(img.frame_count(), 1);
        assert_eq!(img.as_bytes(0).unwrap(), &[20, 10, 255, 128]);

        let rgb = decode_raw_rgba_or_rgb(&[255, 10, 20], 1, 1, false).unwrap();
        assert_eq!(rgb.as_bytes(0).unwrap(), &[20, 10, 255, 255]);
    }

    #[test]
    fn decodes_animated_gif_and_computes_frame_schedule() {
        // Build a minimal 2-frame animated GIF in memory using image::codecs::gif::GifEncoder.
        let mut gif_bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif_bytes);
            encoder
                .set_repeat(image::codecs::gif::Repeat::Infinite)
                .unwrap();
            let f1 = image::Frame::from_parts(
                image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255])),
                0,
                0,
                image::Delay::from_numer_denom_ms(50, 1),
            );
            let f2 = image::Frame::from_parts(
                image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 255, 0, 255])),
                0,
                0,
                image::Delay::from_numer_denom_ms(80, 1),
            );
            encoder.encode_frames([f1, f2]).unwrap();
        }

        assert_eq!(sniff_image_format(&gif_bytes), Some(ImageFormat::Gif));
        let render_img = decode_encoded_image(&gif_bytes, None).unwrap();
        assert_eq!(render_img.frame_count(), 2);
        let (delays, total) = compute_frame_schedule(&render_img);
        assert_eq!(delays.len(), 2);
        assert!(delays.iter().all(|&d| d >= 20));
        assert!(total >= 100);

        let t0 = Instant::now();
        assert_eq!(frame_index_at(&delays, total, t0, t0), 0);
        assert_eq!(
            frame_index_at(
                &delays,
                total,
                t0,
                t0 + Duration::from_millis(delays[0] + 5)
            ),
            1
        );
    }

    #[test]
    fn assembles_kitty_zlib_chunks_and_query() {
        use flate2::Compression;
        use flate2::write::ZlibEncoder;
        use std::io::Write;

        let mut asm = KittyAssembler::new();
        let mut q_params = HashMap::new();
        q_params.insert("a".into(), "q".into());
        q_params.insert("i".into(), "7".into());
        match asm.feed(q_params, Vec::new(), None).unwrap() {
            Some(KittyAction::QueryOk(resp)) => assert_eq!(resp, b"\x1b_Gi=7;OK\x1b\\"),
            _ => panic!("expected QueryOk"),
        }

        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&[10, 20, 30, 255]).unwrap();
        let compressed = enc.finish().unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&compressed);
        let mid = b64.len() / 2;

        let mut p1 = HashMap::new();
        p1.insert("a".into(), "T".into());
        p1.insert("f".into(), "32".into());
        p1.insert("s".into(), "1".into());
        p1.insert("v".into(), "1".into());
        p1.insert("o".into(), "z".into());
        p1.insert("m".into(), "1".into());
        assert!(
            asm.feed(p1, b64.as_bytes()[..mid].to_vec(), None)
                .unwrap()
                .is_none()
        );

        let mut p2 = HashMap::new();
        p2.insert("m".into(), "0".into());
        match asm.feed(p2, b64.as_bytes()[mid..].to_vec(), None).unwrap() {
            Some(KittyAction::Place { image, .. }) => {
                assert_eq!(image.as_bytes(0).unwrap(), &[30, 20, 10, 255]);
            }
            _ => panic!("expected Place"),
        }
    }

    #[test]
    fn kitty_temp_file_check_blocks_arbitrary_deletion() {
        let normal_tmp = std::env::temp_dir().join("delphin-arbitrary-file.png");
        std::fs::write(&normal_tmp, b"x").unwrap();
        assert!(!is_safe_kitty_temp_file(&normal_tmp));
        let _ = std::fs::remove_file(&normal_tmp);

        let kitty_tmp = std::env::temp_dir().join("tty-graphics-protocol-1234.png");
        std::fs::write(&kitty_tmp, b"x").unwrap();
        assert!(is_safe_kitty_temp_file(&kitty_tmp));
        let _ = std::fs::remove_file(&kitty_tmp);
    }
}
