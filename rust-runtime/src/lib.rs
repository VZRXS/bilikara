// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

#[cfg(feature = "native-host")]
pub mod announcements;
mod app_state;
mod artifact_service;
mod bilibili_service;
mod cache_application;
mod cache_runtime;
#[cfg(feature = "native-host")]
pub mod cast_compositor;
#[cfg(feature = "native-host")]
pub mod cast_platform;
#[cfg(feature = "native-host")]
pub mod cast_samples;
pub mod catalog_maintenance;
mod cloudflare_service;
mod desktop_login;
mod diagnostics;
#[cfg(feature = "native-host")]
pub mod dlna;
mod download_pacing;
pub mod experimental_libav;
mod ffi;
mod file_publication;
mod gatcha_refresh;
mod gatcha_refresh_ffi;
mod gatcha_repository;
mod http_client;
mod http_downloader;
mod internet_remote;
mod json_http;
mod login_service;
mod loudness;
mod media_backend;
mod media_routing;
#[cfg(feature = "native-host")]
pub mod native_host;
mod native_host_storage;
mod native_video;
#[cfg(feature = "native-host")]
pub mod network_platform;
mod networking;
pub mod playlist_export;
#[cfg(feature = "portable-loudness")]
pub mod portable_loudness;
mod qr_image;
mod refused_content;
pub mod shared_catalog;
mod status_service;
mod system_fonts;
pub mod update_installer;
mod youtube;

pub use app_state::{
    AppSnapshot, AppState, AppStateRequest, AppStateResponse, AppStateSeed, BackupSeed, CacheEvent,
    HistoryEntry, PersistenceEffects, PersistenceSnapshot, PlayerSettingsSeed, PlaylistItem,
    PlaylistItemPatch, SessionArchiveSeed, SessionPlayedEntry, execute_app_state,
    execute_app_state_json, initialize_app_state_once, initialize_native_host,
};
pub use bilibili_service::{
    BilibiliDashRequest, BilibiliDashResult, BilibiliServiceError, BilibiliStream,
    fetch_dash_playurl,
};
pub use cache_runtime::orchestration::{
    Command as CacheOrchestrationCommand, ExternalAttempt as ExternalCacheAttempt,
    Facts as CacheOrchestrationFacts, execute as execute_cache_orchestration,
};
pub use cache_runtime::{CacheRuntimeCommand, CacheRuntimeError, execute_cache_runtime};
pub use diagnostics::{DiagnosticError, DiagnosticRequest, DiagnosticResult};
pub use ffi::{
    bilikara_runtime_abi_version, bilikara_runtime_app_state_request, bilikara_runtime_download,
    bilikara_runtime_free_string, bilikara_runtime_media_inspect, bilikara_runtime_media_normalize,
    bilikara_runtime_media_probe, bilikara_runtime_media_startup, bilikara_runtime_service,
    bilikara_runtime_status_service,
};
pub use gatcha_repository::{GatchaRepositoryError, GatchaRepositoryRequest, execute_gatcha};
pub use http_downloader::{
    DownloadCandidate, DownloadError, DownloadErrorKind, DownloadProgress, DownloadRequest,
    DownloadResult, HttpHeader, download_to_path,
};
pub use json_http::{JsonHttpError, JsonHttpRequest, JsonHttpResult};
pub use media_backend::{
    ExpectedMediaKind, MediaError, MediaErrorKind, MediaNormalizeRequest, MediaNormalizeResult,
    MediaPathRequest, MediaProbe, normalize_media, probe_media,
};
pub use native_video::{
    NativeVideoError, NativeVideoRequest, VideoOperation, VideoServiceError, VideoServiceRequest,
    execute_video, fetch_native_video,
};
#[cfg(feature = "native-host")]
pub use networking::local_transport_addresses;
pub use networking::{
    InterfaceAddress, NetworkAddressRequest, NetworkAddressResult, detect_lan_ipv4_addresses,
    local_lan_ipv4_addresses, rank_lan_ipv4_candidates,
};
pub use qr_image::{QrImageError, QrImageErrorKind, generate_qr_png};
pub use status_service::{
    BilibiliLoginFacts, BilibiliLoginSnapshot, BilibiliLoginStatus, BilibiliLoginUpdate,
    GachaTaskSnapshot, GachaTaskStatus, GachaTaskUpdate, RuntimeStatusService,
};
pub use update_installer::{
    LaunchUpdateHelperRequest, PrepareUpdateRequest, PrepareUpdateResult, UpdateInstallerError,
};
