// Spicetify extension: sends Spotify's own synced lyrics and exact playback clock to Auri.
// Nothing leaves this computer: the only recipient is the local app.
(function auriBridge() {
  if (!window.Spicetify?.Player?.addEventListener || !Spicetify.CosmosAsync) {
    setTimeout(auriBridge, 300);
    return;
  }

  // Also written in src/infrastructure/spotify_bridge.rs.
  const BRIDGE = "http://127.0.0.1:47921";
  let loadedUri = null;
  let payload = null;
  let hasSpicyForUri = null;
  let lastSentPos = 0;
  let lastSentAt = 0;
  let lastSentPlaying = false;

  // Fails quietly while Auri is not running.
  const post = (path, body) => {
    try {
      fetch(BRIDGE + path, { method: "POST", body }).catch(() => {});
    } catch {}
  };
  const send = () => payload && post("/lyrics", payload);

  const resolveArtUrl = (item) => {
    const meta = item?.metadata;
    const raw =
      meta?.image_xlarge_url ||
      meta?.image_large_url ||
      meta?.image_url ||
      meta?.image_small_url ||
      item?.images?.[0]?.url ||
      "";
    if (typeof raw !== "string" || !raw) return undefined;
    if (raw.startsWith("spotify:image:")) {
      return `https://i.scdn.co/image/${raw.slice("spotify:image:".length)}`;
    }
    return raw.startsWith("https://") ? raw : undefined;
  };

  // Spotify's own clock, which Windows SMTC only reports every few seconds.
  const sendPosition = () => {
    try {
      const item = Spicetify.Player.data?.item;
      if (!item?.metadata) return;
      const pos = Math.round(Number(Spicetify.Player.getProgress?.()) || 0);
      const playing = Boolean(Spicetify.Player.isPlaying?.());
      lastSentPos = pos;
      lastSentAt = Date.now();
      lastSentPlaying = playing;
      post("/position", JSON.stringify({
        title: item.metadata.title,
        artist: item.metadata.artist_name,
        positionMs: pos,
        isPlaying: playing,
        artUrl: resolveArtUrl(item),
      }));
    } catch {}
  };

  // Detect seek jumps immediately and keep drift tightly clamped during playback.
  const onProgress = () => {
    try {
      const item = Spicetify.Player.data?.item;
      if (!item?.metadata) return;
      const now = Date.now();
      const elapsed = now - lastSentAt;
      const pos = Math.round(Number(Spicetify.Player.getProgress?.()) || 0);
      const playing = Boolean(Spicetify.Player.isPlaying?.());
      const expected = lastSentPlaying ? lastSentPos + elapsed : lastSentPos;
      const jumped = Math.abs(pos - expected) > 100;
      if (jumped || playing !== lastSentPlaying || elapsed >= 1000) {
        sendPosition();
      }
    } catch {}
  };

  const stamp = (ms, angle = false) => {
    const clamped = Math.max(0, Number(ms) || 0);
    const minutes = String(Math.floor(clamped / 60000)).padStart(2, "0");
    const seconds = ((clamped % 60000) / 1000).toFixed(3).padStart(6, "0");
    return angle ? `<${minutes}:${seconds}>` : `[${minutes}:${seconds}]`;
  };

  const formatLine = (line) => {
    const prefix = stamp(line.startTimeMs);
    if (!line.words || line.words === "♪") return prefix;
    const syls = Array.isArray(line.syllables) ? line.syllables : [];
    if (syls.length > 0 && syls.some((s) => Number(s.startTimeMs) > 0)) {
      let out = prefix;
      let cursor = 0;
      for (const s of syls) {
        const len = Number(s.numChars) || 0;
        const piece = len > 0 ? line.words.slice(cursor, cursor + len) : "";
        cursor += len;
        if (piece) out += stamp(s.startTimeMs, true) + piece;
      }
      if (cursor < line.words.length) out += line.words.slice(cursor);
      return out;
    }
    return prefix + line.words;
  };

  // Recursively locate a Spicy Lyrics payload (Syllable or Line) in single or batched responses.
  const findSpicyData = (obj, depth = 0) => {
    if (!obj || typeof obj !== "object" || depth > 5) return null;
    if ((obj.Type === "Syllable" || obj.Type === "Line") && Array.isArray(obj.Content)) {
      return obj;
    }
    if (Array.isArray(obj)) {
      for (const el of obj) {
        const hit = findSpicyData(el, depth + 1);
        if (hit) return hit;
      }
      return null;
    }
    for (const key of Object.keys(obj)) {
      const hit = findSpicyData(obj[key], depth + 1);
      if (hit) return hit;
    }
    return null;
  };

  // Convert Spicy Lyrics syllable JSON into YRC format so Auri preserves exact syllable start & end.
  const convertSpicy = (data) => {
    if (!data || !Array.isArray(data.Content)) return null;
    if (data.Type === "Syllable") {
      const out = [];
      for (const item of data.Content) {
        const lead = item?.Lead;
        if (!lead || !Array.isArray(lead.Syllables) || lead.Syllables.length === 0) continue;
        const syls = lead.Syllables;
        const lineStart = Math.max(
          0,
          Math.round((Number(lead.StartTime) || Number(syls[0].StartTime) || 0) * 1000)
        );
        const last = syls[syls.length - 1];
        const lineEnd = Math.max(
          lineStart + 100,
          Math.round((Number(lead.EndTime) || Number(last.EndTime) || 0) * 1000)
        );
        let lineStr = `[${lineStart},${lineEnd - lineStart}]`;
        for (const s of syls) {
          const st = Math.max(0, Math.round((Number(s.StartTime) || 0) * 1000));
          const en = Math.max(st + 20, Math.round((Number(s.EndTime) || 0) * 1000));
          const txt = String(s.Text ?? "") + (s.IsPartOfWord ? "" : " ");
          if (txt) lineStr += `(${st},${en - st},0)${txt}`;
        }
        out.push(lineStr);
      }
      return out.length > 0 ? { wordLyrics: out.join("\n") } : null;
    }
    if (data.Type === "Line") {
      const out = [];
      for (const item of data.Content) {
        if (typeof item?.Text !== "string") continue;
        const st = Math.max(0, Math.round((Number(item.StartTime) || 0) * 1000));
        out.push(stamp(st) + item.Text);
      }
      return out.length > 0 ? { syncedLyrics: out.join("\n") } : null;
    }
    return null;
  };

  // Non-invasive pass-through observer for Spicy Lyrics API responses inside Spotify.
  if (!window.__auriFetchWrapped && typeof window.fetch === "function") {
    window.__auriFetchWrapped = true;
    const origFetch = window.fetch.bind(window);
    window.fetch = function (...args) {
      const resPromise = origFetch(...args);
      try {
        const url = typeof args[0] === "string" ? args[0] : args[0]?.url || "";
        if (url.toLowerCase().includes("spicylyrics")) {
          resPromise
            .then((res) => {
              if (!res || !res.ok) return;
              res
                .clone()
                .json()
                .then((json) => {
                  const spicy = findSpicyData(json);
                  const converted = convertSpicy(spicy);
                  const item = Spicetify.Player.data?.item;
                  if (!converted || !item?.metadata) return;
                  loadedUri = item.uri ?? loadedUri;
                  hasSpicyForUri = item.uri ?? null;
                  payload = JSON.stringify({
                    title: item.metadata.title,
                    artist: item.metadata.artist_name,
                    duration: Number(item.metadata.duration) / 1000,
                    ...converted,
                  });
                  send();
                })
                .catch(() => {});
            })
            .catch(() => {});
        }
      } catch {}
      return resPromise;
    };
  }

  async function load() {
    try {
      sendPosition();
      const item = Spicetify.Player.data?.item;
      loadedUri = item?.uri ?? null;
      payload = null;
      const [, type, id] = loadedUri?.split(":") ?? [];
      if (type !== "track") return;

      let body;
      try {
        body = await Spicetify.CosmosAsync.get(
          `https://spclient.wg.spotify.com/color-lyrics/v2/track/${id}?format=json&vocalRemoval=false&market=from_token`
        );
      } catch {
        return; // No lyrics for this track.
      }
      const syncType = body?.lyrics?.syncType;
      const lines = body?.lyrics?.lines;
      if (
        item.uri !== loadedUri ||
        hasSpicyForUri === item.uri ||
        !Array.isArray(lines) ||
        lines.length === 0 ||
        (syncType !== "LINE_SYNCED" && syncType !== "SYLLABLE_SYNCED")
      ) {
        return;
      }

      payload = JSON.stringify({
        title: item.metadata.title,
        artist: item.metadata.artist_name,
        duration: Number(item.metadata.duration) / 1000,
        // A bare timestamp marks a pause, which Spotify writes as a music note.
        syncedLyrics: lines.map(formatLine).join("\n"),
      });
      send();
    } catch {}
  }

  try {
    Spicetify.Player.addEventListener("songchange", load);
    Spicetify.Player.addEventListener("onplaypause", sendPosition);
    Spicetify.Player.addEventListener("onprogress", onProgress);
    // Re-sent so that Auri started mid-song still gets it.
    setInterval(() => {
      try {
        if (Spicetify.Player.data?.item?.uri === loadedUri) send();
        else load();
      } catch {}
    }, 3000);
    setInterval(sendPosition, 1000);
    load();
  } catch {}
})();
