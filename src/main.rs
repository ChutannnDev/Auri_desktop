#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod application;
mod domain;
mod infrastructure;
#[cfg(test)]
mod lyric_lab;
mod presentation;

use application::AppServices;
use infrastructure::amll_adapter::{AmllTtmlAdapter, CompositeLyricsAdapter};
use infrastructure::error_log;
use infrastructure::kugou_adapter::KugouLyricsAdapter;
use infrastructure::lrclib_adapter::LrclibAdapter;
use infrastructure::musixmatch_adapter::MusixmatchLyricsAdapter;
use infrastructure::netease_adapter::NeteaseLyricsAdapter;
use infrastructure::qqmusic_adapter::QqMusicLyricsAdapter;
use infrastructure::romanizer_adapter::OfflineRomanizerAdapter;
use infrastructure::settings_store::JsonSettingsStore;
use infrastructure::single_instance::{SingleInstanceGuard, MAIN_INSTANCE_MUTEX};
use infrastructure::smtc_adapter::WindowsSmtcAdapter;
use infrastructure::spotify_bridge::SpotifyBridge;
use infrastructure::startup_registry::{run_media_watcher, RegistryStartupAdapter, WATCH_ARG};
use domain::LyricsProviderPort;
use presentation::window::run_native_island;
use std::sync::Arc;

fn main() {
    error_log::install_panic_hook();

    if std::env::args().any(|arg| arg == WATCH_ARG) {
        run_media_watcher();
        return;
    }

    let Some(_instance_guard) = SingleInstanceGuard::acquire(MAIN_INSTANCE_MUTEX) else {
        return;
    };

    let providers: Vec<Box<dyn LyricsProviderPort>> = vec![
        Box::new(AmllTtmlAdapter::new()),
        Box::new(KugouLyricsAdapter::new()),
        Box::new(NeteaseLyricsAdapter::new()),
        Box::new(QqMusicLyricsAdapter::new()),
        Box::new(LrclibAdapter::new()),
        Box::new(MusixmatchLyricsAdapter::new()),
    ];
    let lyrics_provider = CompositeLyricsAdapter::new(providers);

    let services = Arc::new(AppServices::new(
        WindowsSmtcAdapter::new(),
        lyrics_provider,
        OfflineRomanizerAdapter::new(),
        JsonSettingsStore::new(),
        RegistryStartupAdapter::new(),
        Box::new(SpotifyBridge::start()),
    ));

    if let Err(err) = run_native_island(services) {
        error_log::log_error(&format!("Auri failed to start: {err}"));
        eprintln!("Auri failed to start: {err}");
    }
}
