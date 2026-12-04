// Spicetify extension: sends Spotify's own synced lyrics and playback position to Spotybuds.
// Nothing leaves this computer: the only recipient is the local app.
(function spotybuds() {
  if (!window.Spicetify?.Player?.addEventListener || !Spicetify.CosmosAsync) {
    setTimeout(spotybuds, 300);
    return;
  }

  // Also written in src/infrastructure/spotify_bridge.rs.
  const BRIDGE = "http://127.0.0.1:47921";
  let loadedUri = null;
  let payload = null;

  // Fails quietly while Spotybuds is not running.
  const post = (path, body) => fetch(BRIDGE + path, { method: "POST", body }).catch(() => {});
  const send = () => payload && post("/lyrics", payload);

  // Spotify's own clock, which Windows only reports every few seconds.
  const sendPosition = () => {
    const item = Spicetify.Player.data?.item;
    if (!item?.metadata) return;
    post("/position", JSON.stringify({
      title: item.metadata.title,
      artist: item.metadata.artist_name,
      positionMs: Math.round(Spicetify.Player.getProgress()),
      isPlaying: Spicetify.Player.isPlaying(),
    }));
  };

  const stamp = (ms) => {
    const minutes = String(Math.floor(ms / 60000)).padStart(2, "0");
    const seconds = ((ms % 60000) / 1000).toFixed(3).padStart(6, "0");
    return `[${minutes}:${seconds}]`;
  };

  async function load() {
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
  // Re-sent so that Spotybuds started mid-song still gets it.
  setInterval(() => (Spicetify.Player.data?.item?.uri === loadedUri ? send() : load()), 3000);
  Spicetify.Player.addEventListener("onplaypause", sendPosition);
  setInterval(sendPosition, 1000);
  load();
})();
