use crate::domain::{
    interpolate_position_ms, AlbumArt, MediaAction, MediaSessionPort, MediaSource, MediaState,
};
use image::imageops::FilterType;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::core::Interface;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionMediaProperties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IInputStream};

/// A track without art is checked again this often (players may send the thumbnail late).
const MISSING_ART_RETRY: Duration = Duration::from_millis(500);

pub struct WindowsSmtcAdapter {
    // ponytail: single-entry cache keyed by "artist::title", with when it was last read
    art_cache: Mutex<(String, Option<Arc<AlbumArt>>, Option<Instant>)>,
    /// Created once; asking Windows for it on every poll is a cross-process round trip.
    manager: Mutex<Option<GlobalSystemMediaTransportControlsSessionManager>>,
}

impl WindowsSmtcAdapter {
    pub fn new() -> Self {
        Self {
            art_cache: Mutex::new((String::new(), None, None)),
            manager: Mutex::new(None),
        }
    }

    fn manager(&self) -> Result<GlobalSystemMediaTransportControlsSessionManager, String> {
        let mut guard = self.manager.lock().map_err(|_| "SMTC manager lock poisoned")?;
        if let Some(m) = guard.as_ref() {
            return Ok(m.clone());
        }
        let m = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .map_err(|e| format!("SMTC RequestAsync failed: {e}"))?
            .get()
            .map_err(|e| format!("SMTC manager await failed: {e}"))?;
        *guard = Some(m.clone());
        Ok(m)
    }

    /// Drops the cached manager so the next poll asks Windows again (e.g. after an error).
    fn reset_manager(&self) {
        if let Ok(mut guard) = self.manager.lock() {
            *guard = None;
        }
    }

    fn get_cached_or_read_art(
        &self,
        cache_key: &str,
        props: &GlobalSystemMediaTransportControlsSessionMediaProperties,
    ) -> Option<Arc<AlbumArt>> {
        if let Ok(guard) = self.art_cache.lock() {
            let recently_missing = guard.2.is_some_and(|t| t.elapsed() < MISSING_ART_RETRY);
            if guard.0 == cache_key && (guard.1.is_some() || recently_missing) {
                return guard.1.as_ref().map(Arc::clone);
            }
        }

        let loaded = read_and_decode_album_art(props);
        if let Ok(mut guard) = self.art_cache.lock() {
            *guard = (cache_key.to_string(), loaded.as_ref().map(Arc::clone), Some(Instant::now()));
        }
        loaded
    }
}

/// Spotify while it plays; otherwise (any-player mode) whichever player is playing, then a
/// paused Spotify, then the session Windows calls current.
fn pick_session(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
    source: MediaSource,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    let mut spotify = None;
    let mut other_playing = None;
    if let Ok(sessions) = manager.GetSessions() {
        for session in sessions {
            let app_id = session
                .SourceAppUserModelId()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let playing = session
                .GetPlaybackInfo()
                .and_then(|info| info.PlaybackStatus())
                .is_ok_and(|s| s == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
            if app_id.contains("spotify") {
                if playing {
                    return Some(session);
                }
                spotify.get_or_insert(session);
            } else if playing && other_playing.is_none() {
                other_playing = Some(session);
            }
        }
    }

    match source {
        MediaSource::SpotifyOnly => spotify,
        MediaSource::AnyPlayer => other_playing
            .or(spotify)
            .or_else(|| manager.GetCurrentSession().ok()),
    }
}

fn current_windows_filetime_100ns() -> Option<i64> {
    let unix = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let secs = unix.as_secs() as i64 + 11_644_473_600;
    let subsec_100ns = (unix.subsec_nanos() / 100) as i64;
    Some(secs * 10_000_000 + subsec_100ns)
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rn = r as f32 / 255.0;
    let gn = g as f32 / 255.0;
    let bn = b as f32 / 255.0;
    let max = rn.max(gn).max(bn);
    let min = rn.min(gn).min(bn);
    let l = (max + min) * 0.5;
    if (max - min).abs() < f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - rn).abs() < f32::EPSILON {
        (gn - bn) / d + if gn < bn { 6.0 } else { 0.0 }
    } else if (max - gn).abs() < f32::EPSILON {
        (bn - rn) / d + 2.0
    } else {
        (rn - gn) / d + 4.0
    };
    h /= 6.0;
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let hue2rgb = |p: f32, q: f32, mut t: f32| -> f32 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            return p + (q - p) * 6.0 * t;
        }
        if t < 0.5 {
            return q;
        }
        if t < 2.0 / 3.0 {
            return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
        }
        p
    };
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    (
        hue2rgb(p, q, h + 1.0 / 3.0),
        hue2rgb(p, q, h),
        hue2rgb(p, q, h - 1.0 / 3.0),
    )
}

fn extract_accent_from_rgba(rgba: &[u8]) -> Option<(f32, f32, f32)> {
    const BUCKETS: usize = 24;
    let mut weights = [0.0f32; BUCKETS];
    let mut h_sum = [0.0f32; BUCKETS];
    let mut s_sum = [0.0f32; BUCKETS];
    let mut l_sum = [0.0f32; BUCKETS];

    for px in rgba.chunks_exact(4) {
        if px[3] < 128 {
            continue;
        }
        let (h, s, l) = rgb_to_hsl(px[0], px[1], px[2]);
        if l < 0.22 || l > 0.88 || s < 0.22 {
            continue;
        }
        let w = s * (1.0 - (l - 0.5).abs());
        let idx = ((h * BUCKETS as f32) as usize) % BUCKETS;
        weights[idx] += w;
        h_sum[idx] += h * w;
        s_sum[idx] += s * w;
        l_sum[idx] += l * w;
    }

    let (best_idx, &best_w) = weights
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))?;
    if best_w <= 0.0 {
        return None;
    }

    let avg_h = h_sum[best_idx] / best_w;
    let avg_s = (s_sum[best_idx] / best_w).clamp(0.65, 0.92);
    let avg_l = (l_sum[best_idx] / best_w).clamp(0.58, 0.72);
    Some(hsl_to_rgb(avg_h, avg_s, avg_l))
}

fn extract_palette_from_rgba(
    rgba: &[u8],
    w: usize,
    h: usize,
    fallback: Option<(f32, f32, f32)>,
) -> [(f32, f32, f32); 4] {
    let fb = fallback.unwrap_or((0.36, 0.28, 0.72));
    let mut sum_r = [0.0f32; 4];
    let mut sum_g = [0.0f32; 4];
    let mut sum_b = [0.0f32; 4];
    let mut sum_w = [0.0f32; 4];

    for y in (0..h).step_by(2) {
        let qy = usize::from(y >= h / 2);
        for x in (0..w).step_by(2) {
            let idx = (y * w + x) * 4;
            if idx + 3 >= rgba.len() || rgba[idx + 3] < 128 {
                continue;
            }
            let r = rgba[idx];
            let g = rgba[idx + 1];
            let b = rgba[idx + 2];
            let (_, s, l) = rgb_to_hsl(r, g, b);
            let weight = 0.2 + s * 1.4 * (1.0 - (l - 0.5).abs());
            let q = qy * 2 + usize::from(x >= w / 2);
            sum_r[q] += (r as f32 / 255.0) * weight;
            sum_g[q] += (g as f32 / 255.0) * weight;
            sum_b[q] += (b as f32 / 255.0) * weight;
            sum_w[q] += weight;
        }
    }

    let mut out = [fb; 4];
    for q in 0..4 {
        if sum_w[q] > 0.0 {
            let r = ((sum_r[q] / sum_w[q]) * 255.0).round() as u8;
            let g = ((sum_g[q] / sum_w[q]) * 255.0).round() as u8;
            let b = ((sum_b[q] / sum_w[q]) * 255.0).round() as u8;
            let (h_val, s_val, l_val) = rgb_to_hsl(r, g, b);
            // Rich atmospheric mesh colors: vibrant enough to glow, dark enough for white lyrics
            let s_tuned = (s_val * 1.25).clamp(0.38, 0.86);
            let l_tuned = l_val.clamp(0.22, 0.48);
            out[q] = hsl_to_rgb(h_val, s_tuned, l_tuned);
        }
    }
    out
}

fn build_blurred_bg_bgra(img: &image::DynamicImage) -> (u32, u32, Vec<u8>) {
    const W: usize = 48;
    const H: usize = 48;
    let small = img.resize_to_fill(W as u32, H as u32, FilterType::Triangle).to_rgba8();
    let raw = small.as_raw();

    // Pre-boost vivid hues before blurring so colorful accents survive surrounding neutrals
    let mut cur: Vec<[f32; 3]> = raw
        .chunks_exact(4)
        .map(|px| {
            let (h_v, s_v, l_v) = rgb_to_hsl(px[0], px[1], px[2]);
            let (r, g, b) = hsl_to_rgb(h_v, (s_v * 1.45).clamp(0.0, 1.0), l_v);
            [r, g, b]
        })
        .collect();
    let mut tmp = vec![[0.0f32; 3]; W * H];

    // 3-pass separable box blur (radius 5) approximates a silky Gaussian blur with pure color clouds
    let r: isize = 5;
    for _ in 0..3 {
        // Horizontal
        for y in 0..H {
            for x in 0..W {
                let mut acc = [0.0f32; 3];
                let mut cnt = 0.0f32;
                for dx in -r..=r {
                    let nx = (x as isize + dx).clamp(0, W as isize - 1) as usize;
                    let p = cur[y * W + nx];
                    acc[0] += p[0];
                    acc[1] += p[1];
                    acc[2] += p[2];
                    cnt += 1.0;
                }
                tmp[y * W + x] = [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt];
            }
        }
        // Vertical
        for y in 0..H {
            for x in 0..W {
                let mut acc = [0.0f32; 3];
                let mut cnt = 0.0f32;
                for dy in -r..=r {
                    let ny = (y as isize + dy).clamp(0, H as isize - 1) as usize;
                    let p = tmp[ny * W + x];
                    acc[0] += p[0];
                    acc[1] += p[1];
                    acc[2] += p[2];
                    cnt += 1.0;
                }
                cur[y * W + x] = [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt];
            }
        }
    }

    // Rich Apple Music / Spicy Lyrics color grading: lush saturation + deep shadows for crisp lyrics
    let mut bgra = Vec::with_capacity(W * H * 4);
    for [r_f, g_f, b_f] in cur {
        let (h_v, s_v, l_v) = rgb_to_hsl(
            (r_f * 255.0).round() as u8,
            (g_f * 255.0).round() as u8,
            (b_f * 255.0).round() as u8,
        );
        let l_curved = (l_v * l_v * (3.0 - 2.0 * l_v) * 0.72 + l_v * 0.16).clamp(0.05, 0.56);
        let (nr, ng, nb) = hsl_to_rgb(h_v, (s_v * 1.55).clamp(0.0, 0.96), l_curved);
        bgra.push((nb * 255.0).round().clamp(0.0, 255.0) as u8);
        bgra.push((ng * 255.0).round().clamp(0.0, 255.0) as u8);
        bgra.push((nr * 255.0).round().clamp(0.0, 255.0) as u8);
        bgra.push(255u8);
    }

    (W as u32, H as u32, bgra)
}

pub fn decode_album_art_bytes(bytes: &[u8]) -> Option<Arc<AlbumArt>> {
    let img = image::load_from_memory(bytes).ok()?;
    let (bg_blur_w, bg_blur_h, bg_blur_bgra) = build_blurred_bg_bgra(&img);
    let resized = img.resize_to_fill(96, 96, FilterType::Triangle).to_rgba8();
    let rgba = resized.as_raw();
    let accent_rgb = extract_accent_from_rgba(rgba);
    let palette = extract_palette_from_rgba(rgba, 96, 96, accent_rgb);

    // Convert RGBA8 to premultiplied BGRA8 for Direct2D
    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        let a = px[3] as u16;
        let r = ((px[0] as u16 * a) / 255) as u8;
        let g = ((px[1] as u16 * a) / 255) as u8;
        let b = ((px[2] as u16 * a) / 255) as u8;
        bgra.push(b);
        bgra.push(g);
        bgra.push(r);
        bgra.push(px[3]);
    }

    Some(Arc::new(AlbumArt {
        width: 96,
        height: 96,
        bgra_premul: bgra,
        accent_rgb,
        palette,
        bg_blur_w,
        bg_blur_h,
        bg_blur_bgra,
    }))
}

fn read_and_decode_album_art(
    props: &GlobalSystemMediaTransportControlsSessionMediaProperties,
) -> Option<Arc<AlbumArt>> {
    let thumb_ref = props.Thumbnail().ok()?;
    let stream = thumb_ref.OpenReadAsync().ok()?.get().ok()?;
    let _ = stream.Seek(0);
    const MAX_ART_BYTES: usize = 12 * 1024 * 1024;
    let size_u64 = stream.Size().unwrap_or(0);
    if size_u64 as usize > MAX_ART_BYTES {
        return None;
    }
    let expected = if size_u64 > 0 {
        size_u64 as usize
    } else {
        MAX_ART_BYTES
    };

    let input_stream: IInputStream = stream
        .GetInputStreamAt(0)
        .or_else(|_| stream.cast())
        .ok()?;
    let reader = DataReader::CreateDataReader(&input_stream).ok()?;
    let mut bytes = Vec::with_capacity(expected.min(256 * 1024));
    while bytes.len() < expected {
        let want = (expected - bytes.len()).min(65536) as u32;
        let loaded = reader.LoadAsync(want).ok()?.get().ok()? as usize;
        if loaded == 0 {
            break;
        }
        let start = bytes.len();
        bytes.resize(start + loaded, 0);
        reader.ReadBytes(&mut bytes[start..]).ok()?;
    }
    if bytes.is_empty() {
        return None;
    }

    decode_album_art_bytes(&bytes)
}

impl WindowsSmtcAdapter {
    fn read_with_manager(
        &self,
        manager: &GlobalSystemMediaTransportControlsSessionManager,
        source: MediaSource,
    ) -> Result<Option<MediaState>, String> {
        let Some(session) = pick_session(manager, source) else {
            return Ok(None);
        };

        let source_app = session
            .SourceAppUserModelId()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();

        let props = session
            .TryGetMediaPropertiesAsync()
            .map_err(|e| format!("TryGetMediaPropertiesAsync failed: {e}"))?
            .get()
            .map_err(|e| format!("MediaProperties await failed: {e}"))?;

        let title = props.Title().map(|s| s.to_string_lossy()).unwrap_or_default();
        let artist = props.Artist().map(|s| s.to_string_lossy()).unwrap_or_default();
        let album = props
            .AlbumTitle()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();

        if title.trim().is_empty() && artist.trim().is_empty() {
            return Ok(None);
        }

        let cache_key = format!("{artist}::{title}");
        let album_art = self.get_cached_or_read_art(&cache_key, &props);

        let is_playing = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .map(|status| status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
            .unwrap_or(false);

        let (position_ms, duration_ms) = if let Ok(timeline) = session.GetTimelineProperties() {
            let base_pos_ms = timeline.Position().map(|d| d.Duration / 10_000).unwrap_or(0);
            let dur_ms = timeline.EndTime().map(|d| d.Duration / 10_000).unwrap_or(0);
            let updated_ft = timeline.LastUpdatedTime().ok().map(|dt| dt.UniversalTime);
            let now_ft = current_windows_filetime_100ns();
            let pos = interpolate_position_ms(base_pos_ms, dur_ms, is_playing, updated_ft, now_ft);
            (pos, dur_ms.max(0))
        } else {
            (0, 0)
        };

        Ok(Some(MediaState {
            title,
            artist,
            album,
            is_playing,
            position_ms,
            duration_ms,
            source_app,
            album_art,
        }))
    }

}

impl MediaSessionPort for WindowsSmtcAdapter {
    fn read_current_media(&self, source: MediaSource) -> Result<Option<MediaState>, String> {
        let result = self.read_with_manager(&self.manager()?, source);
        if result.is_err() {
            self.reset_manager();
        }
        result
    }

    fn send_control(&self, action: MediaAction, source: MediaSource) -> Result<(), String> {
        let manager = self.manager()?;

        let Some(session) = pick_session(&manager, source) else {
            return Err("No active media session".into());
        };

        match action {
            MediaAction::Toggle => {
                session
                    .TryTogglePlayPauseAsync()
                    .map_err(|e| format!("TryTogglePlayPauseAsync failed: {e}"))?
                    .get()
                    .map_err(|e| format!("TogglePlayPause await failed: {e}"))?;
            }
            MediaAction::Next => {
                session
                    .TrySkipNextAsync()
                    .map_err(|e| format!("TrySkipNextAsync failed: {e}"))?
                    .get()
                    .map_err(|e| format!("SkipNext await failed: {e}"))?;
            }
            MediaAction::Prev => {
                session
                    .TrySkipPreviousAsync()
                    .map_err(|e| format!("TrySkipPreviousAsync failed: {e}"))?
                    .get()
                    .map_err(|e| format!("SkipPrevious await failed: {e}"))?;
            }
            MediaAction::Seek(pos_ms) => {
                let ticks = pos_ms.max(0).saturating_mul(10_000);
                session
                    .TryChangePlaybackPositionAsync(ticks)
                    .map_err(|e| format!("TryChangePlaybackPositionAsync failed: {e}"))?
                    .get()
                    .map_err(|e| format!("ChangePlaybackPosition await failed: {e}"))?;
            }
        }

        Ok(())
    }
}
