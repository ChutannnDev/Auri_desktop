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
  let lastSentPos = 0;
  let lastSentAt = 0;
  let lastSentPlaying = false;

  // Fails quietly while Auri is not running.
  const post = (path, body) => fetch(BRIDGE + path, { method: "POST", body }).catch(() => {});
  const send = () => payload && post("/lyrics", payload);

  // Spotify's own clock, which Windows SMTC only reports every few seconds.
  const sendPosition = () => {
    const item = Spicetify.Player.data?.item;
    if (!item?.metadata) return;
    const pos = Math.round(Spicetify.Player.getProgress());
    const playing = Spicetify.Player.isPlaying();
    lastSentPos = pos;
    lastSentAt = Date.now();
    lastSentPlaying = playing;
    post("/position", JSON.stringify({
      title: item.metadata.title,
      artist: item.metadata.artist_name,
      positionMs: pos,
      isPlaying: playing,
    }));
  };

  // Detect seek jumps immediately and keep drift tightly clamped during playback.
  const onProgress = () => {
    const item = Spicetify.Player.data?.item;
    if (!item?.metadata) return;
    const now = Date.now();
    const elapsed = now - lastSentAt;
    const pos = Math.round(Spicetify.Player.getProgress());
    const playing = Spicetify.Player.isPlaying();
    const expected = lastSentPlaying ? lastSentPos + elapsed : lastSentPos;
    const jumped = Math.abs(pos - expected) > 250;
    if (jumped || playing !== lastSentPlaying || elapsed >= 450) {
      sendPosition();
    }
  };

  const stamp = (ms) => {
    const minutes = String(Math.floor(ms / 60000)).padStart(2, "0");
    const seconds = ((ms % 60000) / 1000).toFixed(3).padStart(6, "0");
    return `[${minutes}:${seconds}]`;
  };

  async function load() {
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
    if (item.uri !== loadedUri || body?.lyrics?.syncType !== "LINE_SYNCED") return;

    payload = JSON.stringify({
      title: item.metadata.title,
      artist: item.metadata.artist_name,
      duration: Number(item.metadata.duration) / 1000,
      // A bare timestamp marks a pause, which Spotify writes as a music note.
      syncedLyrics: body.lyrics.lines
        .map((line) => stamp(Number(line.startTimeMs)) + (line.words === "♪" ? "" : line.words))
        .join("\n"),
    });
    send();
  }

  Spicetify.Player.addEventListener("songchange", load);
  Spicetify.Player.addEventListener("onplaypause", sendPosition);
  Spicetify.Player.addEventListener("onprogress", onProgress);
  // Re-sent so that Auri started mid-song still gets it.
  setInterval(() => (Spicetify.Player.data?.item?.uri === loadedUri ? send() : load()), 3000);
  setInterval(sendPosition, 500);
  load();
})();
