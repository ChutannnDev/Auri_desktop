use crate::domain::lrc::{
    detect_line_language, detect_song_language, estimate_word_timing,
    map_text_to_syllable_curve, parse_lrc, parse_word_lyrics, patch_provider_romaji_line,
    split_background, validate_provider_romaji,
};
use crate::domain::matching::{
    align_lyrics_to_reference, clean_media_metadata, drop_other_versions, has_missing_intro,
    match_track, rank_lyrics, same_timing, search_query_parts,
};
use crate::domain::{
    AlbumArt, AppSettings, BridgeTrack, LyricLine, LyricWord, LyricsBridgePort, LyricsProviderPort,
    LyricsRecord, LyricsSource, MediaAction, MediaSessionPort, MediaSource, MediaState, RomanizerPort,
    SettingsPort, SongLanguage, StallClock, StartupPort, TrackLyrics,
};
use crate::infrastructure::smtc_adapter::decode_album_art_bytes;
use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn is_spotify(media: &MediaState) -> bool {
    media.source_app.to_ascii_lowercase().contains("spotify")
}

/// What was found online for one song.
struct SongLyrics {
    /// The best result of each source, most trusted first.
    options: Vec<(LyricsRecord, Vec<LyricLine>)>,
    /// Options already romanized; built only when shown. Tuple tracks whether it was aligned
    /// to Spotify's bridge timestamps.
    built: HashMap<LyricsSource, (Arc<TrackLyrics>, bool)>,
    /// False when a provider failed or missed the deadline.
    complete: bool,
}

pub struct AppServices<
    M: MediaSessionPort,
    L: LyricsProviderPort,
    R: RomanizerPort,
    S: SettingsPort,
    U: StartupPort,
> {
    media: M,
    lyrics: L,
    romanizer: R,
    settings: S,
    startup: U,
    bridge: Box<dyn LyricsBridgePort>,
    /// The last pushed track and what was built from it.
    bridge_cache: Mutex<Option<(Arc<BridgeTrack>, Arc<TrackLyrics>)>>,
    // ponytail: unbounded per-session HashMap cache; cap with LRU only if someone runs Spotybuds for months
    lyrics_cache: Mutex<HashMap<String, SongLyrics>>,
    /// Keeps other players' lyrics moving when they report a frozen position.
    stall_clock: Mutex<StallClock>,
    /// Fallback album art cached by `track_key` (from Spotify CDN or iTunes Search API).
    art_cache: Mutex<HashMap<String, Arc<AlbumArt>>>,
    started: Instant,
}

impl<
        M: MediaSessionPort,
        L: LyricsProviderPort,
        R: RomanizerPort,
        S: SettingsPort,
        U: StartupPort,
    > AppServices<M, L, R, S, U>
{
    pub fn new(
        media: M,
        lyrics: L,
        romanizer: R,
        settings: S,
        startup: U,
        bridge: Box<dyn LyricsBridgePort>,
    ) -> Self {
        Self {
            media,
            lyrics,
            romanizer,
            settings,
            startup,
            bridge,
            bridge_cache: Mutex::new(None),
            lyrics_cache: Mutex::new(HashMap::new()),
            stall_clock: Mutex::new(StallClock::default()),
            art_cache: Mutex::new(HashMap::new()),
            started: Instant::now(),
        }
    }

    pub fn load_settings(&self) -> AppSettings {
        self.settings.load()
    }

    pub fn save_settings(&self, settings: &AppSettings) {
        self.settings.save(settings);
    }

    pub fn apply_startup(&self, mode: crate::domain::StartupMode) -> Result<(), String> {
        self.startup.set_startup_mode(mode)
    }

    pub fn warmup_romanizer(&self) {
        let _ = self.romanizer.romanize("あ", SongLanguage::Ja);
        self.lyrics.warmup();
    }

    pub fn poll_media(&self, source: MediaSource) -> Result<Option<MediaState>, String> {
        let mut media = self.media.read_current_media(source)?;
        if let Some(media) = media.as_mut() {
            if is_spotify(media) {
                self.follow_spotify_clock(media);
            } else {
                self.tidy_other_player(media);
            }
            if media.album_art.is_none() {
                if let Some(cached) = self.cached_fallback_art(&media.track_key()) {
                    media.album_art = Some(cached);
                }
            }
        }
        Ok(media)
    }

    /// Browsers and local players: clean the reported names, and keep time moving when the
    /// player does not report progress.
    fn tidy_other_player(&self, media: &mut MediaState) {
        (media.title, media.artist) = clean_media_metadata(&media.title, &media.artist);
        let now_ms = self.started.elapsed().as_millis() as i64;
        if let Ok(mut clock) = self.stall_clock.lock() {
            media.position_ms = clock.position(
                &media.track_key(),
                media.position_ms,
                media.duration_ms,
                media.is_playing,
                now_ms,
            );
        }
    }

    /// Replaces the Windows position with Spotify's own while it reports the same track.
    fn follow_spotify_clock(&self, media: &mut MediaState) {
        if !is_spotify(media) {
            return;
        }
        let Some((clock, age_ms)) = self.bridge.clock() else {
            return;
        };
        let same_track = match_track(
            (&media.title, &media.artist, None),
            (&clock.title, &clock.artist, 0.0),
        )
        .is_some_and(|(name_rank, _)| name_rank == 0);
        if same_track {
            // Album cover never expires while on the same track (even when Spotify is backgrounded).
            if media.album_art.is_none() {
                if let Some(cached) = self.cached_fallback_art(&media.track_key()) {
                    media.album_art = Some(cached);
                }
            }
            if let Some(position_ms) = clock.position_after(age_ms) {
                media.position_ms = if media.duration_ms > 0 {
                    position_ms.min(media.duration_ms)
                } else {
                    position_ms
                };
                media.is_playing = clock.is_playing;
            }
        }
    }

    fn cached_fallback_art(&self, track_key: &str) -> Option<Arc<AlbumArt>> {
        self.art_cache.lock().ok()?.get(track_key).map(Arc::clone)
    }

    fn is_trusted_art_url(url: &str) -> bool {
        let Some(rest) = url.strip_prefix("https://") else {
            return false;
        };
        let host = rest.split('/').next().unwrap_or("");
        host.ends_with(".scdn.co")
            || host.ends_with(".spotifycdn.com")
            || host.ends_with(".mzstatic.com")
    }

    fn download_art_url(url: &str) -> Option<Arc<AlbumArt>> {
        if !Self::is_trusted_art_url(url) {
            return None;
        }
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(3))
            .timeout_read(Duration::from_secs(4))
            .build();
        agent.get(url).call().ok().and_then(|resp| {
            let mut bytes = Vec::new();
            resp.into_reader()
                .take(6 * 1024 * 1024)
                .read_to_end(&mut bytes)
                .ok()?;
            decode_album_art_bytes(&bytes)
        })
    }

    /// Background fallback cover art fetcher when Windows SMTC omits the thumbnail:
    /// tries Spotify bridge's `artUrl` first, then the free iTunes Search API.
    pub fn fetch_fallback_album_art(&self, media: &MediaState) -> Option<Arc<AlbumArt>> {
        let key = media.track_key();
        if let Some(cached) = self.cached_fallback_art(&key) {
            return Some(cached);
        }

        // 1. Direct Spotify CDN URL from Spicetify bridge (if available for this track).
        if is_spotify(media) {
            if let Some((clock, _)) = self.bridge.clock() {
                let same_track = match_track(
                    (&media.title, &media.artist, None),
                    (&clock.title, &clock.artist, 0.0),
                )
                .is_some_and(|(name_rank, _)| name_rank == 0);
                if same_track {
                    if let Some(url) = clock.art_url.as_deref() {
                        if let Some(art) = Self::download_art_url(url) {
                            if let Ok(mut guard) = self.art_cache.lock() {
                                guard.insert(key, Arc::clone(&art));
                            }
                            return Some(art);
                        }
                    }
                }
            }
        }

        // 2. Universal free fallback: iTunes Search API (works for Spotify, YouTube, and local MP3s).
        let (clean_title, clean_artist) = search_query_parts(&media.title, &media.artist);
        let term = format!("{clean_artist} {clean_title}").trim().to_string();
        if term.is_empty() {
            return None;
        }
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(3))
            .timeout_read(Duration::from_secs(4))
            .build();
        let val: serde_json::Value = agent
            .get("https://itunes.apple.com/search")
            .query("term", &term)
            .query("media", "music")
            .query("entity", "song")
            .query("limit", "5")
            .call()
            .ok()?
            .into_json()
            .ok()?;

        let results = val.get("results")?.as_array()?;
        let duration_sec = (media.duration_ms > 0).then(|| media.duration_ms as f64 / 1000.0);
        let best_url = results
            .iter()
            .filter_map(|item| {
                let title = item.get("trackName")?.as_str()?;
                let artist = item.get("artistName")?.as_str()?;
                let dur = item
                    .get("trackTimeMillis")
                    .and_then(|v| v.as_f64())
                    .map(|ms| ms / 1000.0)
                    .unwrap_or(0.0);
                let url = item.get("artworkUrl100")?.as_str()?;
                let score = match_track((&media.title, &media.artist, duration_sec), (title, artist, dur))?;
                Some((score, url))
            })
            .min_by_key(|(score, _)| *score)
            .map(|(_, url)| url.replace("100x100bb", "300x300bb"))
            .or_else(|| {
                // If duration differed (e.g. YouTube MV), accept the first matching title/artist result.
                results.iter().find_map(|item| {
                    let title = item.get("trackName")?.as_str()?;
                    let artist = item.get("artistName")?.as_str()?;
                    let url = item.get("artworkUrl100")?.as_str()?;
                    match_track((&media.title, &media.artist, None), (title, artist, 0.0))?;
                    Some(url.replace("100x100bb", "300x300bb"))
                })
            })?;

        let art = Self::download_art_url(&best_url)?;
        if let Ok(mut guard) = self.art_cache.lock() {
            guard.insert(key, Arc::clone(&art));
        }
        Some(art)
    }

    /// Registers a wake callback fired immediately when Spotify pushes a new position or lyrics.
    pub fn set_bridge_wake(&self, cb: Box<dyn Fn() + Send + Sync>) {
        self.bridge.set_wake_callback(cb);
    }

    /// Reads Spotify's live bridge clock directly for `media` with zero polling delay.
    pub fn live_spotify_clock(&self, media: &MediaState) -> Option<(i64, bool)> {
        if !is_spotify(media) {
            return None;
        }
        let (clock, age_ms) = self.bridge.clock()?;
        let same_track = match_track(
            (&media.title, &media.artist, None),
            (&clock.title, &clock.artist, 0.0),
        )
        .is_some_and(|(name_rank, _)| name_rank == 0);
        if !same_track {
            return None;
        }
        let pos = clock.position_after(age_ms)?;
        let clamped = if media.duration_ms > 0 {
            pos.min(media.duration_ms)
        } else {
            pos
        };
        Some((clamped, clock.is_playing))
    }

    /// True when the Spicetify bridge has a fresh playback clock for `media`.
    pub fn has_fresh_bridge_clock(&self, media: &MediaState) -> bool {
        self.live_spotify_clock(media).is_some()
    }

    pub fn control_media(&self, action: MediaAction, source: MediaSource) -> Result<(), String> {
        self.media.send_control(action, source)
    }

    /// Online lyrics for the track: from `choice` when that source has them, else the best one.
    /// `song_start` fetches a partial cached result again; a failed refetch keeps it.
    pub fn load_track_lyrics(
        &self,
        media: &MediaState,
        choice: Option<LyricsSource>,
        song_start: bool,
    ) -> Result<Arc<TrackLyrics>, String> {
        let key = media.track_key();
        let cached_complete = self
            .lyrics_cache
            .lock()
            .ok()
            .and_then(|cache| cache.get(&key).map(|song| song.complete));
        if cached_complete == Some(true) || (cached_complete.is_some() && !song_start) {
            if let Some(cached) = self.show_cached(media, choice) {
                return Ok(cached);
            }
        }

        let duration_sec = if media.duration_ms > 0 {
            Some(media.duration_ms as f64 / 1000.0)
        } else {
            None
        };

        let fetched = self
            .lyrics
            .fetch_all(&media.title, &media.artist, &media.album, duration_sec);
        let (candidates, mut complete) = match fetched {
            Ok(fetched) => fetched,
            Err(e) => return self.show_cached(media, choice).ok_or(e),
        };
        let candidates = drop_other_versions(&media.title, candidates);
        let mut options = rank_lyrics(&media.title, &media.artist, candidates.clone(), duration_sec);

        // YouTube MVs / Live MVs and downloaded MP3s often have extra intro/outro silence or
        // applause, making their duration > 4s off from the studio master. Retry without a
        // strict duration filter for non-Spotify players when nothing matched.
        if options.is_empty() && !is_spotify(media) && duration_sec.is_some() {
            options = rank_lyrics(&media.title, &media.artist, candidates, None);
            if options.is_empty() {
                if let Ok((retry_cands, retry_complete)) =
                    self.lyrics.fetch_all(&media.title, &media.artist, &media.album, None)
                {
                    let retry_cands = drop_other_versions(&media.title, retry_cands);
                    options = rank_lyrics(&media.title, &media.artist, retry_cands, None);
                    complete = retry_complete;
                }
            }
        }

        let song = SongLyrics {
            options,
            built: HashMap::new(),
            complete,
        };
        if let Ok(mut guard) = self.lyrics_cache.lock() {
            // A partial refetch never replaces a result that had more sources.
            let keep_old = !complete
                && guard
                    .get(&key)
                    .is_some_and(|old| old.options.len() > song.options.len());
            if !keep_old {
                guard.insert(key.clone(), song);
            }
        }
        Ok(self.show_cached(media, choice).unwrap_or_default())
    }

    /// `None` when the song has not been fetched yet.
    fn show_cached(&self, media: &MediaState, choice: Option<LyricsSource>) -> Option<Arc<TrackLyrics>> {
        let key = media.track_key();
        let spotify_ref = self
            .matching_bridge_track(media)
            .and_then(|t| self.build_bridge_lyrics(t));

        let cached_entry = {
            let cache = self.lyrics_cache.lock().ok()?;
            let song = cache.get(&key)?;
            let chosen = song.options.iter().find(|(r, _)| Some(r.source) == choice);
            let Some((record, lines)) = chosen.or_else(|| song.options.first()) else {
                return Some(Arc::default());
            };
            if let Some((built, aligned)) = song.built.get(&record.source) {
                if *aligned || spotify_ref.is_none() {
                    return Some(Arc::clone(built));
                }
                Err((record.source, Arc::clone(built)))
            } else {
                Ok((record.clone(), lines.clone()))
            }
        };

        match cached_entry {
            Err((source, existing)) => {
                let mut shifted = (*existing).clone();
                if let Some(ref_lyrics) = spotify_ref.as_deref() {
                    align_lyrics_to_reference(&mut shifted.lines, &ref_lyrics.lines);
                }
                let aligned = Arc::new(shifted);
                if let Some(song) = self.lyrics_cache.lock().ok()?.get_mut(&key) {
                    song.built.insert(source, (Arc::clone(&aligned), true));
                }
                Some(aligned)
            }
            Ok((record, lines)) => {
                // Built unlocked: romanizing must not stall the poller.
                let source = record.source;
                let mut prepared = self.prepare_lyrics(record, lines);
                let aligned = if let Some(ref_lyrics) = spotify_ref.as_deref() {
                    align_lyrics_to_reference(&mut prepared.lines, &ref_lyrics.lines);
                    true
                } else {
                    false
                };
                let built = Arc::new(prepared);
                if let Some(song) = self.lyrics_cache.lock().ok()?.get_mut(&key) {
                    song.built.insert(source, (Arc::clone(&built), aligned));
                }
                Some(built)
            }
        }
    }

    /// Re-aligns an already-built online source if Spotify's bridge lyrics arrived after it.
    pub fn sync_cached_with_bridge(
        &self,
        media: &MediaState,
        choice: Option<LyricsSource>,
    ) -> Option<Arc<TrackLyrics>> {
        if choice == Some(LyricsSource::Spotify) {
            return None;
        }
        let needs_align = self.lyrics_cache.lock().ok().is_some_and(|cache| {
            cache.get(&media.track_key()).is_some_and(|song| {
                let target_source = choice
                    .and_then(|c| song.options.iter().find(|(r, _)| r.source == c))
                    .or_else(|| song.options.first())
                    .map(|(r, _)| r.source);
                target_source.is_some_and(|src| {
                    song.built.get(&src).is_some_and(|(_, aligned)| !*aligned)
                })
            })
        });
        if !needs_align {
            return None;
        }
        self.matching_bridge_track(media)?;
        self.show_cached(media, choice)
    }

    /// Every source that has lyrics for this track, in priority order.
    pub fn lyrics_sources(&self, media: &MediaState) -> Vec<LyricsSource> {
        let mut sources = Vec::new();
        if self.matching_bridge_track(media).is_some() {
            sources.push(LyricsSource::Spotify);
        }
        if let Ok(cache) = self.lyrics_cache.lock() {
            if let Some(song) = cache.get(&media.track_key()) {
                sources.extend(song.options.iter().map(|(r, _)| r.source));
            }
        }
        sources
    }

    /// Lyrics Spotify pushed for this track.
    /// - Explicit `Spotify` choice always uses Spotify's bridge lyrics.
    /// - Explicit online choice uses that online source (aligned to Spotify's timestamps).
    /// - In `Auto` mode, ranks Spotify's bridge record directly against all online candidates
    ///   using `rank_lyrics` (Spotify wins ties; an online source beats Spotify when it scores
    ///   higher under the ranking rules, e.g. real word timing or higher accuracy, or when it
    ///   includes intro lyrics that Spotify skipped).
    pub fn bridge_lyrics(
        &self,
        media: &MediaState,
        choice: Option<LyricsSource>,
    ) -> Option<Arc<TrackLyrics>> {
        let track = self.matching_bridge_track(media)?;
        let built = self.build_bridge_lyrics(Arc::clone(&track))?;
        if choice == Some(LyricsSource::Spotify) {
            return Some(built);
        }

        let key = media.track_key();
        let duration_sec = (media.duration_ms > 0).then(|| media.duration_ms as f64 / 1000.0);
        let spotify_record = LyricsRecord {
            track_name: Some(track.title.clone()),
            artist_name: Some(track.artist.clone()),
            source: LyricsSource::Spotify,
            ..track.record.clone()
        };

        let prefer_online = self.lyrics_cache.lock().ok().is_some_and(|cache| {
            cache.get(&key).is_some_and(|song| match choice {
                Some(wanted) => song.options.iter().any(|(r, _)| r.source == wanted),
                None => {
                    if song.options.is_empty() {
                        return false;
                    }
                    let mut all_records = Vec::with_capacity(song.options.len() + 1);
                    all_records.push(spotify_record);
                    all_records.extend(song.options.iter().map(|(r, _)| r.clone()));
                    let ranked = rank_lyrics(&media.title, &media.artist, all_records, duration_sec);
                    if let Some((winner_rec, winner_lines)) = ranked.first() {
                        if winner_rec.source != LyricsSource::Spotify {
                            let mut aligned = winner_lines.clone();
                            align_lyrics_to_reference(&mut aligned, &built.lines);
                            if same_timing(&aligned, &built.lines) {
                                return true;
                            }
                        }
                    }
                    // Also prefer the top online source if it fixes an intro Spotify skipped.
                    song.options.first().is_some_and(|(_, raw_lines)| {
                        let mut aligned = raw_lines.clone();
                        align_lyrics_to_reference(&mut aligned, &built.lines);
                        same_timing(&aligned, &built.lines)
                            && has_missing_intro(&aligned, &built.lines)
                    })
                }
            })
        });
        (!prefer_online).then_some(built)
    }

    fn matching_bridge_track(&self, media: &MediaState) -> Option<Arc<BridgeTrack>> {
        if !is_spotify(media) {
            return None;
        }
        let track = self.bridge.latest()?;
        let duration_sec = (media.duration_ms > 0).then(|| media.duration_ms as f64 / 1000.0);
        let (name_rank, _) = match_track(
            (&media.title, &media.artist, duration_sec),
            (
                &track.title,
                &track.artist,
                track.record.duration.unwrap_or(0.0),
            ),
        )?;
        (name_rank == 0).then_some(track)
    }

    fn build_bridge_lyrics(&self, track: Arc<BridgeTrack>) -> Option<Arc<TrackLyrics>> {
        let mut cache = self.bridge_cache.lock().ok()?;
        if let Some((source, built)) = cache.as_ref() {
            if Arc::ptr_eq(source, &track) {
                return Some(Arc::clone(built));
            }
        }
        let lines = track
            .record
            .word_lyrics
            .as_deref()
            .map(|w| parse_word_lyrics(w, &[]))
            .filter(|v| !v.is_empty())
            .or_else(|| track.record.synced_lyrics.as_deref().map(parse_lrc))
            .unwrap_or_default();
        if lines.is_empty() {
            return None;
        }
        let record = LyricsRecord {
            source: LyricsSource::Spotify,
            ..track.record.clone()
        };
        let built = Arc::new(self.prepare_lyrics(record, lines));
        *cache = Some((track, Arc::clone(&built)));
        Some(built)
    }

    /// Adds estimated word timing and romanization to a chosen record.
    fn prepare_lyrics(&self, rec: LyricsRecord, mut lines: Vec<LyricLine>) -> TrackLyrics {
        let word_timed = lines.iter().any(|l| !l.words.is_empty());
        estimate_word_timing(&mut lines);
        let combined: String = if !lines.is_empty() {
            lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            rec.plain_lyrics.clone().unwrap_or_default()
        };

        let lang = detect_song_language(&combined);
        split_background(&mut lines);
        for line in &mut lines {
            self.romanize_line(line, lang);
            if let Some(background) = line.background.as_deref_mut() {
                self.romanize_line(background, lang);
            }
        }

        TrackLyrics {
            source: Some(rec.source),
            lines,
            word_timed,
            plain_lyrics: rec.plain_lyrics,
            instrumental: rec.instrumental,
            language: Some(lang),
        }
    }

    fn romanize_line(&self, line: &mut LyricLine, song: SongLanguage) {
        let lang = detect_line_language(&line.text, song);
        if line
            .romanized_text
            .as_deref()
            .is_some_and(|r| !validate_provider_romaji(&line.text, r, lang))
        {
            line.romanized_text = None;
            line.romanized_words.clear();
        } else if line.romanized_text.is_some() {
            patch_provider_romaji_line(line, lang);
        }
        if lang == SongLanguage::Other {
            return;
        }
        // Preserve validated provider romaji (AMLL x-roman / Kugou KRC); otherwise auto-romanize
        if line.romanized_text.is_none() {
            // Japanese kanji readings need the whole line, not one syllable at a time.
            if line.words.len() >= 2 && lang != SongLanguage::Ja {
                let original: Vec<u16> = line.text.encode_utf16().collect();
                let piece_inputs: Vec<(&str, bool)> = line
                    .words
                    .iter()
                    .map(|w| {
                        let at = w.utf16_start as usize;
                        let spaced = lang != SongLanguage::Ko
                            || [at.checked_sub(1), Some(at)]
                                .into_iter()
                                .flatten()
                                .any(|i| original.get(i) == Some(&u16::from(b' ')));
                        (w.text.as_str(), spaced)
                    })
                    .collect();

                if let Some(romanized_pieces) = self.romanizer.romanize_pieces(&piece_inputs, lang) {
                    let mut joined = String::new();
                    let mut rwords = Vec::with_capacity(line.words.len());
                    for ((w, (_, spaced)), piece) in line
                        .words
                        .iter()
                        .zip(&piece_inputs)
                        .zip(romanized_pieces)
                    {
                        let trimmed = piece.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if !joined.is_empty() && *spaced {
                            joined.push(' ');
                        }
                        let utf16_start = joined.encode_utf16().count() as u32;
                        joined.push_str(trimmed);
                        let utf16_len = trimmed.encode_utf16().count() as u32;
                        rwords.push(LyricWord {
                            text: trimmed.to_string(),
                            start_ms: w.start_ms,
                            end_ms: w.end_ms,
                            utf16_start,
                            utf16_len,
                        });
                    }
                    if !joined.is_empty() {
                        line.romanized_text = Some(joined);
                        line.romanized_words = rwords;
                    }
                }
            } else if let Some(rom) = self.romanizer.romanize(&line.text, lang) {
                let rom_words = map_text_to_syllable_curve(
                    &rom,
                    &line.words,
                    line.end_ms,
                );
                line.romanized_text = Some(rom);
                line.romanized_words = rom_words;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::BridgeClock;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct DummyMedia;
    impl MediaSessionPort for DummyMedia {
        fn read_current_media(&self, _source: MediaSource) -> Result<Option<MediaState>, String> {
            Ok(None)
        }
        fn send_control(&self, _action: MediaAction, _source: MediaSource) -> Result<(), String> {
            Ok(())
        }
    }

    struct DummyRomanizer;
    impl RomanizerPort for DummyRomanizer {
        fn romanize(&self, _text: &str, _lang: SongLanguage) -> Option<String> {
            None
        }
    }

    struct DummySettings;
    impl SettingsPort for DummySettings {
        fn load(&self) -> AppSettings {
            AppSettings::default()
        }
        fn save(&self, _settings: &AppSettings) {}
    }

    struct DummyStartup;
    impl StartupPort for DummyStartup {
        fn set_startup_mode(&self, _mode: crate::domain::StartupMode) -> Result<(), String> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct DummyBridge(Option<Arc<BridgeTrack>>, Option<(BridgeClock, i64)>);
    impl LyricsBridgePort for DummyBridge {
        fn latest(&self) -> Option<Arc<BridgeTrack>> {
            self.0.clone()
        }
        fn clock(&self) -> Option<(BridgeClock, i64)> {
            self.1.clone()
        }
    }

    struct FlakyLyricsProvider {
        should_fail: AtomicBool,
        calls: AtomicUsize,
    }

    impl LyricsProviderPort for FlakyLyricsProvider {
        fn fetch(
            &self,
            _track_name: &str,
            _artist_name: &str,
            _album_name: &str,
            _duration_sec: Option<f64>,
        ) -> Result<Vec<LyricsRecord>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.should_fail.load(Ordering::SeqCst) {
                Err("network error".into())
            } else {
                Ok(vec![LyricsRecord {
                    duration: Some(180.0),
                    synced_lyrics: Some("[00:01.00]Line one".into()),
                    ..Default::default()
                }])
            }
        }
    }

    #[test]
    fn uses_pushed_lyrics_only_for_the_playing_spotify_track() {
        let pushed = Arc::new(BridgeTrack {
            title: "Song".into(),
            artist: "Artist".into(),
            record: LyricsRecord {
                duration: Some(180.0),
                synced_lyrics: Some("[00:01.00]From Spotify".into()),
                ..Default::default()
            },
        });
        let services = AppServices::new(
            DummyMedia,
            FlakyLyricsProvider {
                should_fail: AtomicBool::new(false),
                calls: AtomicUsize::new(0),
            },
            DummyRomanizer,
            DummySettings,
            DummyStartup,
            Box::new(DummyBridge(Some(pushed), None)),
        );
        let mut media = MediaState {
            title: "Song".into(),
            artist: "Artist, Guest".into(),
            album: "Album".into(),
            is_playing: true,
            position_ms: 0,
            duration_ms: 180_000,
            source_app: "Spotify.exe".into(),
            album_art: None,
        };

        let first = services.bridge_lyrics(&media, None).unwrap();
        assert_eq!(first.lines[0].text, "From Spotify");
        assert!(Arc::ptr_eq(&first, &services.bridge_lyrics(&media, None).unwrap()));

        media.title = "Another".into();
        assert!(services.bridge_lyrics(&media, None).is_none());
        media.title = "Song".into();
        media.source_app = "chrome.exe".into();
        assert!(services.bridge_lyrics(&media, None).is_none());
    }

    #[test]
    fn spotify_bridge_is_prioritized_above_online_sources_unless_user_overrides() {
        struct WordTimed;
        impl LyricsProviderPort for WordTimed {
            fn fetch(
                &self,
                _: &str,
                _: &str,
                _: &str,
                _: Option<f64>,
            ) -> Result<Vec<LyricsRecord>, String> {
                Ok(vec![LyricsRecord {
                    word_lyrics: Some("[1000,900](1000,900,0)Same line".into()),
                    ..Default::default()
                }])
            }
        }
        for (stamp, expect_online_in_auto) in [("00:01.20", true), ("00:09.00", false)] {
            let services = AppServices::new(
                DummyMedia,
                WordTimed,
                DummyRomanizer,
                DummySettings,
                DummyStartup,
                Box::new(DummyBridge(Some(Arc::new(BridgeTrack {
                    title: "Song".into(),
                    artist: "Artist".into(),
                    record: LyricsRecord {
                        synced_lyrics: Some(format!("[{stamp}]Same line")),
                        ..Default::default()
                    },
                })), None)),
            );
            let media = MediaState {
                title: "Song".into(),
                artist: "Artist".into(),
                album: String::new(),
                is_playing: true,
                position_ms: 0,
                duration_ms: 180_000,
                source_app: "Spotify.exe".into(),
                album_art: None,
            };
            assert!(services.bridge_lyrics(&media, None).is_some());
            services.load_track_lyrics(&media, None, true).unwrap();
            // Auto mode uses word-synced online lyrics when they match Spotify's timing;
            // otherwise falls back to Spotify's own bridge lyrics.
            assert_eq!(services.bridge_lyrics(&media, None).is_none(), expect_online_in_auto);

            // Spotify is listed first; explicit user choice always overrides.
            use LyricsSource::{Lrclib, Spotify};
            assert_eq!(services.lyrics_sources(&media), vec![Spotify, Lrclib]);
            assert!(services.bridge_lyrics(&media, Some(Lrclib)).is_none());
            let pushed = services.bridge_lyrics(&media, Some(Spotify)).unwrap();
            assert_eq!(pushed.source, Some(Spotify));
        }
    }

    #[test]
    fn replaces_non_latin_romanization_and_keeps_korean_word_spacing() {
        struct Echo;
        impl RomanizerPort for Echo {
            fn romanize(&self, text: &str, lang: SongLanguage) -> Option<String> {
                (lang == SongLanguage::Ko).then(|| "x".repeat(text.trim().chars().count()))
            }
        }
        let services = AppServices::new(
            DummyMedia,
            FlakyLyricsProvider {
                should_fail: AtomicBool::new(false),
                calls: AtomicUsize::new(0),
            },
            Echo,
            DummySettings,
            DummyStartup,
            Box::new(DummyBridge::default()),
        );
        // A stray kana line must not stop the Korean line from being romanized.
        let lines = crate::domain::lrc::parse_word_lyrics(
            "[0,900](0,300,0)보(300,300,0)름 (600,300,0)밤\n[1000,500](1000,500,0)あ",
            &[vec!["啵 ".into(), "楞 ".into(), "半".into()]],
        );
        let built = services.prepare_lyrics(LyricsRecord::default(), lines);
        assert_eq!(built.lines[0].romanized_text.as_deref(), Some("xx x"));
        assert_eq!(built.lines[0].romanized_words[1].utf16_start, 1);
    }

    #[test]
    fn follows_spotify_clock_only_while_fresh_and_for_the_same_track() {
        struct Playing;
        impl MediaSessionPort for Playing {
            fn read_current_media(&self, _: MediaSource) -> Result<Option<MediaState>, String> {
                Ok(Some(MediaState {
                    title: "Song".into(),
                    artist: "Artist".into(),
                    album: String::new(),
                    is_playing: true,
                    position_ms: 10_000,
                    duration_ms: 180_000,
                    source_app: "Spotify.exe".into(),
                    album_art: None,
                }))
            }
            fn send_control(&self, _: MediaAction, _: MediaSource) -> Result<(), String> {
                Ok(())
            }
        }
        for (title, is_playing, age_ms, expected) in [
            ("Song", true, 400, 9_400),
            ("Song", false, 400, 9_000),
            ("Song", true, 60_000, 10_000),
            ("Another", true, 400, 10_000),
        ] {
            let clock = BridgeClock {
                title: title.into(),
                artist: "Artist".into(),
                position_ms: 9_000,
                is_playing,
                art_url: None,
            };
            let services = AppServices::new(
                Playing,
                FlakyLyricsProvider {
                    should_fail: AtomicBool::new(false),
                    calls: AtomicUsize::new(0),
                },
                DummyRomanizer,
                DummySettings,
                DummyStartup,
                Box::new(DummyBridge(None, Some((clock, age_ms)))),
            );
            let media = services.poll_media(MediaSource::SpotifyOnly).unwrap().unwrap();
            assert_eq!(media.position_ms, expected, "{title} {is_playing} {age_ms}");
        }
    }

    #[test]
    fn does_not_cache_when_lyrics_request_fails() {
        let provider = FlakyLyricsProvider {
            should_fail: AtomicBool::new(true),
            calls: AtomicUsize::new(0),
        };
        let services = AppServices::new(
            DummyMedia,
            provider,
            DummyRomanizer,
            DummySettings,
            DummyStartup,
            Box::new(DummyBridge::default()),
        );
        let media = MediaState {
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            is_playing: true,
            position_ms: 0,
            duration_ms: 180_000,
            source_app: "Spotify.exe".into(),
            album_art: None,
        };

        assert!(services.load_track_lyrics(&media, None, true).is_err());
        assert_eq!(services.lyrics.calls.load(Ordering::SeqCst), 1);

        services.lyrics.should_fail.store(false, Ordering::SeqCst);
        let ok_res = services.load_track_lyrics(&media, None, true).unwrap();
        assert_eq!(ok_res.lines.len(), 1);
        assert_eq!(services.lyrics.calls.load(Ordering::SeqCst), 2);

        let cached = services.load_track_lyrics(&media, None, true).unwrap();
        assert_eq!(cached.lines.len(), 1);
        assert_eq!(services.lyrics.calls.load(Ordering::SeqCst), 2);
    }

    /// Answers like the composite: `complete` false when a source was missing.
    struct PartialLyricsProvider {
        complete: AtomicBool,
        inner: FlakyLyricsProvider,
    }

    impl LyricsProviderPort for PartialLyricsProvider {
        fn fetch(&self, t: &str, a: &str, al: &str, d: Option<f64>) -> Result<Vec<LyricsRecord>, String> {
            self.inner.fetch(t, a, al, d)
        }
        fn fetch_all(
            &self,
            t: &str,
            a: &str,
            al: &str,
            d: Option<f64>,
        ) -> Result<(Vec<LyricsRecord>, bool), String> {
            let records = self.inner.fetch(t, a, al, d)?;
            Ok((records, self.complete.load(Ordering::SeqCst)))
        }
    }

    #[test]
    fn partial_result_is_fetched_again_on_next_song_start_and_kept_on_failure() {
        let services = AppServices::new(
            DummyMedia,
            PartialLyricsProvider {
                complete: AtomicBool::new(false),
                inner: FlakyLyricsProvider {
                    should_fail: AtomicBool::new(false),
                    calls: AtomicUsize::new(0),
                },
            },
            DummyRomanizer,
            DummySettings,
            DummyStartup,
            Box::new(DummyBridge::default()),
        );
        let media = MediaState {
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            is_playing: true,
            position_ms: 0,
            duration_ms: 180_000,
            source_app: "Spotify.exe".into(),
            album_art: None,
        };
        let calls = || services.lyrics.inner.calls.load(Ordering::SeqCst);

        assert_eq!(services.load_track_lyrics(&media, None, true).unwrap().lines.len(), 1);
        assert_eq!(calls(), 1);

        // A source change mid-song uses the cache, partial or not.
        assert_eq!(services.load_track_lyrics(&media, None, false).unwrap().lines.len(), 1);
        assert_eq!(calls(), 1);

        // Next start refetches; a failure keeps what was cached.
        services.lyrics.inner.should_fail.store(true, Ordering::SeqCst);
        assert_eq!(services.load_track_lyrics(&media, None, true).unwrap().lines.len(), 1);
        assert_eq!(calls(), 2);

        // A complete answer is cached for good.
        services.lyrics.inner.should_fail.store(false, Ordering::SeqCst);
        services.lyrics.complete.store(true, Ordering::SeqCst);
        services.load_track_lyrics(&media, None, true).unwrap();
        services.load_track_lyrics(&media, None, true).unwrap();
        assert_eq!(calls(), 3);
    }
}
