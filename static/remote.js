// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

const audioVariantSwitchDebounceMs = 350;
let playbackRestartMenu = null;
let playbackSheetGesture = null;
// Modal autofocus can inherit :focus-visible from an input or keyboard action.
// Track explicit pointer use without blurring controls or disrupting focus traps.
// Before the first key nobody needs the ring, also not on a dialog that opened by itself.
document.documentElement.dataset.remoteInputModality = "pointer";
document.addEventListener("pointerdown", () => {
  document.documentElement.dataset.remoteInputModality = "pointer";
}, true);
// Assistive activation can arrive as a trusted click without a preceding key.
document.addEventListener("click", (event) => {
  if (event.isTrusted && event.detail === 0 && !event.pointerType && !globalThis.BilikaraExportGuard?.typedOnScreen(event)) {
    document.documentElement.dataset.remoteInputModality = "keyboard";
  }
}, true);
document.addEventListener("keydown", (event) => {
  if (!event.altKey && !event.ctrlKey && !event.metaKey && !globalThis.BilikaraExportGuard?.typedOnScreen(event)) {
    document.documentElement.dataset.remoteInputModality = "keyboard";
  }
}, true);
const playerSettingsEchoSuppressMs = 1800;
const remoteVolumeCommitDebounceMs = 160;
const avDelayRequestTimeoutMs = 8000;
const audioVariantRequestTimeoutMs = 8000;
const viewportScaleResetDelaysMs = [0, 120, 360];
const eventStreamInitialRetryMs = 1000;
const eventStreamMaxRetryMs = 15000;
const eventStreamRetryJitterRatio = 0.2;
const stateFallbackRefreshMs = 1000;
const nativeEventStreamDeadlineMs = 12000;
const remoteConnectionOfflineGraceMs = 3000;
const expandedSearchEagerCoverCount = 6;
const d1BrowseItemLimit = 18; // Six visible cards plus at most two pages ahead.
const d1BrowseTagLimit = 450;
const d1BrowseLetters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ#".split("");
const browsePageSize = 100;
const searchResultItemByElement = new WeakMap();
const remoteResultPagers = new WeakMap();
let searchDetailController = null;
const categoryBrowseImageUrls = [
  "/pic/cat_1.jpg",
  "/pic/cat_2.jpg",
  "/pic/cat_3.jpg",
  "/pic/cat_4.jpg",
  "/pic/cat_5.jpg",
  "/pic/cat_6.jpg",
  "/pic/cat_7.jpg",
  "/pic/cat_8.jpg",
  "/pic/cat_9.jpg",
  "/pic/cat_10.jpg",
  "/pic/cat_11.jpg",
  "/pic/cat_12.jpg",
  "/pic/cat_13.jpg",
  "/pic/cat_14.jpg",
  "/pic/cat_15.jpg",
  "/pic/cat_16.jpg",
  "/pic/cat_17.jpg",
  "/pic/cat_18.jpg",
  "/pic/cat_19.jpg",
  "/pic/cat_20.jpg",
  "/pic/cat_21.jpg",
  "/pic/cat_22.jpg",
  "/pic/cat_23.jpg",
  "/pic/cat_24.jpg",
  "/pic/cat_25.jpg",
  "/pic/cat_26.jpg",
  "/pic/cat_27.jpg",
  "/pic/cat_28.jpg",
  "/pic/cat_29.jpg",
  "/pic/cat_30.jpg",
  "/pic/cat_31.jpg",
  "/pic/cat_32.jpg",
  "/pic/cat_33.jpg",
  "/pic/cat_34.jpg",
  "/pic/cat_35.jpg",
  "/pic/cat_36.jpg",
  "/pic/cat_37.jpg",
  "/pic/cat_38.jpg",
  "/pic/cat_39.jpg",
  "/pic/cat_40.jpg",
];
const playerControlStatusSyncTimeoutMs = 3200;
const remoteRatingPromptThreshold = 0.5;
const storageKeys = {
  language: "bilikara.ui.language",
  theme: "bilikara.ui.theme",
};

function categoryBrowseUsesFullFieldSearch(tag) {
  return window.BilikaraCatalogCategories?.usesFullField(tag) || false;
}

const state = {
  language: "zh",
  translations: {},
  translationsLoaded: false,
  clientId: createClientId(),
  disconnectSent: false,
  data: null,
  submitting: false,
  retryActivityById: {},
  retryButtonTimer: null,
  retryButtonDeadline: 0,
  listView: "queue",
  openQueueMenuId: null,
  openHistoryMenuId: null,
  playerControlPendingAction: "",
  playerControlStatusSync: null,
  playerControlStatusRefreshTimers: [],
  playbackSheetSeekScrubbing: false,
  playbackMetadataIdentity: "",
  playbackMetadataLayoutSignature: "",
  playbackMetadataLayoutPendingSignature: "",
  playbackMetadataLayoutFrame: null,
  playbackMetadataLayoutViewportChange: false,
  playbackMetadataLayoutInteractionEnded: false,
  playbackMetadataLayoutDeferred: false,
  playbackMetadataLayoutRunCount: 0,
  playbackMetadataLayoutEvidence: null,
  playbackMetadataPopoverField: "",
  playbackMetadataPopoverAnchor: null,
  playbackDockMarqueeFrame: null,
  playbackDockMarqueeEvidence: null,
  autoRefreshTimer: null,
  stateFallbackFetchInFlight: false,
  audioVariantSwitchInFlight: false,
  audioVariantSwitchUnlockAt: 0,
  audioVariantSwitchTimer: null,
  remoteAvDelaySaving: false,
  remoteVolumeSaveSeq: 0,
  remoteSettingsEchoSuppressUntil: 0,
  remoteLocalVolumePercent: null,
  remoteLocalMuted: null,
  remoteVolumeCommitTimer: null,
  remoteLocalKeyShift: null,
  remoteKeyShiftEchoSuppressUntil: 0,
  remoteKeyShiftSaveSeq: 0,
  audioVariantBarExpanded: false,
  audioVariantBarItemId: "",
  audioVariantBarRenderSignature: "",
  bindingSheetOpen: false,
  bindingIntent: null,
  gatchaFavlistSheetOpen: false,
  gatchaFavlistIntent: null,
  poolConfigSheetOpen: false,
  poolConfigData: null,
  poolConfigLoading: false,
  poolConfigSaving: false,
  poolConfigSequence: 0,
  reorderConfirmSheetOpen: false,
  reorderConfirmIntent: null,
  reorderConfirmSaving: false,
  bindingAccordion: {
    video: false,
    audio: false,
  },
  eventSource: null,
  eventStreamHealthy: false,
  eventStreamReconnectTimer: null,
  eventStreamRetryMs: eventStreamInitialRetryMs,
  gatchaCandidate: null,
  gatchaDrawBusy: false,
  gatchaRequestBusy: false,
  gatchaUidSaving: false,
  gatchaRefreshSaving: false,
  gatchaFavlistSaving: false,
  remoteRequestView: "quick",
  remoteRequestTabsExpanded: false,
  remoteSearchMode: "shared",
  remoteDiscoverMode: "categories",
  remoteSourcesMode: "uids",
  remoteMenuOpen: false,
  remoteQrSectionOpen: false,
  remoteSettingsSectionOpen: false,
  remoteConnectionPhase: "connecting",
  lanDisplaySuspended: document.hidden && window.BilikaraRemoteTransport?.mode !== "internet",
  remoteConnectionOfflineTimer: null,
  remoteConnectionFailureStartedAt: null,
  remoteIssueSignatures: new Set(),
  followBrowseData: null,
  followBrowseSelectedUid: "",
  followBrowseLoading: false,
  followBrowseSeq: 0,
  followBrowseError: "",
  sourcesFollowBrowseRenderSignature: "",
  favlistBrowseData: null,
  favlistBrowseSelectedFolderId: "",
  favlistBrowseLoading: false,
  favlistBrowseSeq: 0,
  favlistBrowseError: "",
  favlistBrowseRenderSignature: "",
  favlistBrowseReloadTimer: null,
  d1BrowseModes: {
    name: { letter: "", tag: "", locale: "", query: "", data: null, loading: false, seq: 0, error: "" },
    artist: { letter: "", tag: "", locale: "", query: "", data: null, loading: false, seq: 0, error: "" },
  },
  requestDetailSelections: {
    shared: { selectedKey: "", focusElement: null },
    local: { selectedKey: "", focusElement: null },
    categories: { selectedKey: "", focusElement: null },
    name: { selectedKey: "", focusElement: null },
    artist: { selectedKey: "", focusElement: null },
    uids: { selectedKey: "", focusElement: null },
    favorites: { selectedKey: "", focusElement: null },
  },
  activeRequestDetailOwner: "",
  categoryBrowseSelectedId: "",
  categoryBrowseQuery: "",
  categoryBrowseItems: [],
  categoryBrowseOffset: 0,
  categoryBrowseHasMore: false,
  categoryBrowseLoading: false,
  categoryBrowseSeq: 0,
  categoryBrowseError: "",
  remoteIdentity: {
    registered: false,
    name: "",
    sessionId: "",
  },
  remoteIdentityChecking: true,
  remoteIdentitySaving: false,
  remoteSessionReentering: false,
  remoteIdentityModalMode: "register",
  remoteIdentityError: "",
  dataRenderSignature: "",
  currentNowPlayingSignature: "",
  currentPlaybackClockSignature: "",
  currentPlaybackClockBaseSeconds: 0,
  currentPlaybackClockDurationSeconds: 0,
  currentPlaybackClockStartedAt: 0,
  currentPlaybackClockPaused: true,
  currentPlaybackClockTimer: null,
  playbackSheetOpen: false,
  playbackSheetCloseTimer: null,
  playbackSheetTransitionSequence: 0,
  playbackSheetScrollLock: null,
  ratingPromptElement: null,
  ratingPromptClosingElement: null,
  ratingPromptItem: null,
  ratingPromptItems: null,
  ratingPromptActiveTab: "current",
  ratingPromptItemId: "",
  ratingPromptBvid: "",
  ratingPromptScore: 5,
  ratingPromptSubmitted: false,
  ratingPromptPreviousFocus: null,
  ratingPromptReturnFocusToDock: false,
  ratingPromptSeenPlayIds: new Set(),
  ratingSubmittedKeys: new Set(),
  ratingPendingKeys: new Set(),
  ratingQueuedKeys: new Set(),
  ratingSavedScores: new Map(),
  ratingPromptScoreDirty: false,
  ratingPromptSubmissionKey: "",
  ratingOptOut: false,
  // Deferred auto-ratings: items that crossed the play threshold but whose
  // auto score=5 has not been submitted yet. The auto-rating fires TWO songs
  // later (when the next-next song starts), so the user has a full song's
  // duration to manually rate first. Map: playId -> { item, playId }.
  pendingAutoRatings: new Map(),
  // Ordered list of playIds waiting to be flushed. On each song transition,
  // the current song's pending auto-rating is moved here. Only the head
  // (oldest) is flushed — this gives a one-song buffer so A's auto-rating
  // fires when C starts, not when B starts.
  autoRatingFlushQueue: [],
  // Track the playId of the song currently being played so we can detect
  // song transitions and flush the previous song's deferred auto-rating.
  ratingCurrentPlayId: "",
  playerControlsRenderSignature: "",
  listHeaderRenderSignature: "",
  queueRenderSignature: "",
  historyRenderSignature: "",
  remoteAccessRenderSignature: "",
  viewportScaleResetTimers: [],
  renderDebounceTimer: null,
  theme: "light",
};

const elements = {
  viewportMeta: document.getElementById("viewport-meta"),
  remoteShell: document.getElementById("remote-shell"),
  languageSwitch: document.getElementById("language-switch"),
  themeSwitch: document.getElementById("theme-switch"),
  remoteMenuToggle: document.getElementById("remote-menu-toggle"),
  menuReconnect: document.getElementById("remote-menu-reconnect"),
  issueReconnect: document.getElementById("remote-issue-reconnect"),
  toastMessage: document.getElementById("remote-toast-message"),
  remoteMenuPanel: document.getElementById("remote-menu-panel"),
  remoteConnectionIndicator: document.getElementById("remote-connection-indicator"),
  remoteConnectionStatusValue: document.getElementById("remote-connection-status-value"),
  remoteQrToggle: document.getElementById("remote-qr-toggle"),
  remoteQrContent: document.getElementById("remote-qr-content"),
  remoteSettingsToggle: document.getElementById("remote-settings-toggle"),
  remoteSettingsContent: document.getElementById("remote-settings-content"),
  remotePopoverQrImage: document.getElementById("remote-popover-qr-image"),
  remotePopoverQrPlaceholder: document.getElementById("remote-popover-qr-placeholder"),
  remotePopoverUrlLink: document.getElementById("remote-popover-url-link"),
  remotePopoverUrlHint: document.getElementById("remote-popover-url-hint"),
  currentTitle: document.getElementById("current-title"),
  currentRequester: document.getElementById("current-requester"),
  currentOwner: document.getElementById("current-owner"),
  playbackMetadataFields: [...document.querySelectorAll("[data-playback-metadata-field]")],
  playbackSheetSummary: document.querySelector(".playback-sheet-summary"),
  playbackSheetSummaryCopy: document.querySelector(".playback-sheet-summary-copy"),
  playbackSheetPrimary: document.querySelector(".playback-sheet-primary"),
  playbackSheetSecondary: document.querySelector(".playback-sheet-secondary"),
  playbackSheetPlaybackGroup: document.querySelector(".playback-sheet-playback-group"),
  playbackMetadataPopover: document.getElementById("playback-metadata-popover"),
  playbackMetadataPopoverText: document.getElementById("playback-metadata-popover-text"),
  currentCacheState: document.getElementById("current-cache-state"),
  currentMeta: document.getElementById("current-meta"),
  audioVariantBar: document.getElementById("audio-variant-bar"),
  audioVariantPopover: document.getElementById("audio-variant-popover"),
  playerControlPanel: document.getElementById("player-control-panel"),
  playbackDock: document.getElementById("playback-dock"),
  playbackDockCoverImage: document.getElementById("playback-dock-cover-image"),
  playbackDockTitle: document.getElementById("playback-dock-title"),
  playbackDockTitleText: document.querySelector("#playback-dock-title .playback-dock-marquee-text"),
  playbackDockRequester: document.getElementById("playback-dock-requester"),
  playbackDockRequesterText: document.querySelector("#playback-dock-requester .playback-dock-marquee-text"),
  playbackDockClock: document.getElementById("playback-dock-clock"),
  playbackDockProgress: document.getElementById("playback-dock-progress"),
  playbackSheet: document.getElementById("playback-sheet"),
  playbackSheetBackdrop: document.getElementById("playback-sheet-backdrop"),
  playbackSheetPanel: document.getElementById("playback-sheet-panel"),
  playbackSheetCollapse: document.getElementById("playback-sheet-collapse"),
  playbackSheetBody: document.getElementById("playback-sheet-body"),
  playbackSheetCoverImage: document.getElementById("playback-sheet-cover-image"),
  playbackSheetClock: document.getElementById("playback-sheet-clock"),
  playbackSheetCurrentTime: document.getElementById("playback-sheet-current-time"),
  playbackSheetDuration: document.getElementById("playback-sheet-duration"),
  playbackSheetSeek: document.getElementById("playback-sheet-seek"),
  remoteAvSyncPanel: document.getElementById("remote-av-sync-panel"),
  remoteAvOffsetInput: document.getElementById("remote-av-offset-input"),
  remoteAvOffsetResetButton: document.getElementById("remote-av-offset-reset-button"),
  remoteAvDelayLockButton: document.getElementById("remote-av-delay-lock-button"),
  remoteVolumePanel: document.getElementById("remote-volume-panel"),
  remoteVolumeMuteButton: document.getElementById("remote-volume-mute-button"),
  remoteVolumeSlider: document.getElementById("remote-volume-slider"),
  remoteVolumeValue: document.getElementById("remote-volume-value"),
  remoteKeyShiftPanel: document.getElementById("remote-key-shift-panel"),
  remoteKeyShiftResetButton: document.getElementById("remote-key-shift-reset-button"),
  remoteKeyShiftDecButton: document.getElementById("remote-key-shift-dec-button"),
  remoteKeyShiftInput: document.getElementById("remote-key-shift-input"),
  remoteKeyShiftIncButton: document.getElementById("remote-key-shift-inc-button"),
  bindingSheet: document.getElementById("binding-sheet"),
  bindingSheetBackdrop: document.getElementById("binding-sheet-backdrop"),
  bindingVideoToggle: document.getElementById("binding-video-toggle"),
  bindingAudioToggle: document.getElementById("binding-audio-toggle"),
  bindingSheetVideoOptionsWrap: document.getElementById("binding-sheet-video-options-wrap"),
  bindingSheetAudioOptionsWrap: document.getElementById("binding-sheet-audio-options-wrap"),
  bindingSheetVideoOptions: document.getElementById("binding-sheet-video-options"),
  bindingSheetAudioOptions: document.getElementById("binding-sheet-audio-options"),
  bindingSheetClose: document.getElementById("binding-sheet-close"),
  bindingSheetCancel: document.getElementById("binding-sheet-cancel"),
  bindingSheetConfirm: document.getElementById("binding-sheet-confirm"),
  gatchaFavlistSheet: document.getElementById("gatcha-favlist-sheet"),
  gatchaFavlistSheetBackdrop: document.getElementById("gatcha-favlist-sheet-backdrop"),
  gatchaFavlistSheetText: document.getElementById("gatcha-favlist-sheet-text"),
  gatchaFavlistSheetOptions: document.getElementById("gatcha-favlist-sheet-options"),
  gatchaFavlistSheetClose: document.getElementById("gatcha-favlist-sheet-close"),
  gatchaFavlistSheetCancel: document.getElementById("gatcha-favlist-sheet-cancel"),
  gatchaFavlistSheetConfirm: document.getElementById("gatcha-favlist-sheet-confirm"),
  poolConfigSheet: document.getElementById("gatcha-pool-config-sheet"),
  poolConfigSheetBackdrop: document.getElementById("gatcha-pool-config-sheet-backdrop"),
  poolConfigSheetClose: document.getElementById("gatcha-pool-config-sheet-close"),
  poolConfigSheetCancel: document.getElementById("gatcha-pool-config-sheet-cancel"),
  poolConfigSheetReset: document.getElementById("gatcha-pool-config-sheet-reset"),
  poolConfigSheetSave: document.getElementById("gatcha-pool-config-sheet-save"),
  poolConfigScope: document.getElementById("gatcha-pool-scope"),
  poolConfigWeightSlider: document.getElementById("gatcha-pool-weight-slider"),
  poolConfigWeightLabel: document.getElementById("gatcha-pool-weight-label"),
  poolConfigUidOptions: document.getElementById("gatcha-pool-uid-options"),
  poolConfigFavlistOptions: document.getElementById("gatcha-pool-favlist-options"),
  poolConfigUidSelectAll: document.getElementById("gatcha-pool-uid-select-all"),
  poolConfigUidSelectNone: document.getElementById("gatcha-pool-uid-select-none"),
  poolConfigFavlistSelectAll: document.getElementById("gatcha-pool-favlist-select-all"),
  poolConfigFavlistSelectNone: document.getElementById("gatcha-pool-favlist-select-none"),
  reorderConfirmSheet: document.getElementById("reorder-confirm-sheet"),
  reorderConfirmSheetBackdrop: document.getElementById("reorder-confirm-sheet-backdrop"),
  reorderConfirmSheetText: document.getElementById("reorder-confirm-sheet-text"),
  reorderConfirmSheetClose: document.getElementById("reorder-confirm-sheet-close"),
  reorderConfirmSheetCancel: document.getElementById("reorder-confirm-sheet-cancel"),
  reorderConfirmSheetConfirm: document.getElementById("reorder-confirm-sheet-confirm"),
  requestPanel: document.querySelector(".request-panel"),
  requestForm: document.getElementById("request-form"),
  remoteRequestPrimaryTabs: document.getElementById("remote-request-primary-tabs"),
  remoteRequestSecondaryNav: document.getElementById("remote-request-secondary-nav"),
  remoteRequestSecondaryBack: document.getElementById("remote-request-secondary-back"),
  remoteRequestSecondarySlot: document.getElementById("remote-request-secondary-slot"),
  remoteSearchToolbar: document.getElementById("remote-search-toolbar"),
  remoteDiscoverToolbar: document.getElementById("remote-discover-toolbar"),
  remoteSourcesToolbar: document.getElementById("remote-sources-toolbar"),
  remoteRequestViewButtons: document.querySelectorAll("[data-remote-request-view]"),
  remoteRequestViewPanels: document.querySelectorAll("[data-remote-request-panel]"),
  remoteSearchModeButtons: document.querySelectorAll("[data-remote-search-mode]"),
  remoteSearchModePanels: document.querySelectorAll("[data-remote-search-panel]"),
  remoteDiscoverModeButtons: document.querySelectorAll("[data-remote-discover-mode]"),
  remoteDiscoverModePanels: document.querySelectorAll("[data-remote-discover-panel]"),
  remoteRequestDiscoverPanel: document.getElementById("remote-request-discover-panel"),
  remoteDiscoverCategoriesPanel: document.getElementById("remote-discover-categories-panel"),
  remoteDiscoverNamePanel: document.getElementById("remote-discover-name-panel"),
  remoteDiscoverArtistPanel: document.getElementById("remote-discover-artist-panel"),
  remoteSourcesModeButtons: document.querySelectorAll("[data-remote-sources-mode]"),
  remoteSourcesModePanels: document.querySelectorAll("[data-remote-sources-panel]"),
  remoteRequestSourcesPanel: document.getElementById("remote-request-sources-panel"),
  remoteIdentityName: document.getElementById("remote-identity-name"),
  remoteIdentityAway: document.getElementById("remote-identity-away"),
  remoteIdentityRename: document.getElementById("remote-identity-rename"),
  remoteIdentityModal: document.getElementById("remote-identity-modal"),
  remoteIdentityBackdrop: document.getElementById("remote-identity-backdrop"),
  remoteIdentityForm: document.getElementById("remote-identity-form"),
  remoteIdentityTitle: document.getElementById("remote-identity-title"),
  remoteIdentityDescription: document.getElementById("remote-identity-description"),
  remoteIdentityInput: document.getElementById("remote-identity-input"),
  remoteIdentityCancel: document.getElementById("remote-identity-cancel"),
  remoteIdentityClose: document.getElementById("remote-identity-close"),
  remoteIdentitySubmit: document.getElementById("remote-identity-submit"),
  urlInput: document.getElementById("url-input"),
  searchForm: document.getElementById("search-form"),
  searchQuery: document.getElementById("search-query"),
  searchButton: document.getElementById("search-button"),
  searchMessage: document.getElementById("search-message"),
  searchResults: document.getElementById("search-results"),
  favlistListView: document.getElementById("favlist-list-view"),
  favlistGrid: document.getElementById("favlist-grid"),
  favlistItemsView: document.getElementById("favlist-items-view"),
  favlistBrowseBack: document.getElementById("favlist-browse-back"),
  favlistBrowseAvatar: document.getElementById("favlist-browse-avatar"),
  favlistBrowseTitle: document.getElementById("favlist-browse-title"),
  favlistBrowseCount: document.getElementById("favlist-browse-count"),
  favlistSearchForm: document.getElementById("favlist-search-form"),
  favlistSearchQuery: document.getElementById("favlist-search-query"),
  favlistSearchButton: document.getElementById("favlist-search-button"),
  favlistSongResults: document.getElementById("favlist-song-results"),
  favlistBrowseMessage: document.getElementById("favlist-browse-message"),
  sourcesFollowListView: document.getElementById("sources-follow-list-view"),
  sourcesFollowUidForm: document.getElementById("sources-follow-uid-form"),
  sourcesFollowUidInput: document.getElementById("sources-follow-uid-input"),
  sourcesAddFollowUidButton: document.getElementById("sources-add-follow-uid-button"),
  sourcesFollowGrid: document.getElementById("sources-follow-grid"),
  sourcesFollowItemsView: document.getElementById("sources-follow-items-view"),
  sourcesFollowBack: document.getElementById("sources-follow-back"),
  sourcesFollowAvatar: document.getElementById("sources-follow-avatar"),
  sourcesFollowTitle: document.getElementById("sources-follow-title"),
  sourcesFollowCount: document.getElementById("sources-follow-count"),
  sourcesFollowSearchForm: document.getElementById("sources-follow-search-form"),
  sourcesFollowSearchQuery: document.getElementById("sources-follow-search-query"),
  sourcesFollowSearchButton: document.getElementById("sources-follow-search-button"),
  sourcesFollowResults: document.getElementById("sources-follow-results"),
  sourcesFollowMessage: document.getElementById("sources-follow-message"),
  sourcesFavlistPullForm: document.getElementById("sources-favlist-pull-form"),
  sourcesFavlistUidInput: document.getElementById("sources-favlist-uid-input"),
  sourcesPullFavlistButton: document.getElementById("sources-pull-favlist-button"),
  sharedSearchForm: document.getElementById("shared-search-form"),
  sharedSearchQuery: document.getElementById("shared-search-query"),
  sharedSearchButton: document.getElementById("shared-search-button"),
  sharedSearchMessage: document.getElementById("shared-search-message"),
  sharedSearchResults: document.getElementById("shared-search-results"),
  addNextButton: document.getElementById("add-next-button"),
  resortPlaylistButton: document.getElementById("resort-playlist-button"),
  refreshButton: document.getElementById("refresh-button"),
  openRatingButton: document.getElementById("open-rating-button"),
  gatchaPoolConfigToggle: document.getElementById("gatcha-pool-config-toggle"),
  gatchaButton: document.getElementById("gatcha-button"),
  gatchaConfirmButton: document.getElementById("gatcha-confirm-button"),
  gatchaRetryButton: document.getElementById("gatcha-retry-button"),
  gatchaInitView: document.getElementById("gatcha-init-view"),
  gatchaResultView: document.getElementById("gatcha-result-view"),
  gatchaCandidateTitle: document.getElementById("gatcha-candidate-title"),
  gatchaCandidateCover: document.getElementById("gatcha-candidate-cover"),
  refreshGatchaCacheButton: document.getElementById("refresh-gatcha-cache-button"),
  gatchaUidMessage: document.getElementById("gatcha-uid-message"),
  listTag: document.getElementById("list-tag"),
  listTitle: document.getElementById("list-title"),
  listTitleText: document.getElementById("list-title-text"),
  listCount: document.getElementById("list-count"),
  queueViewButton: document.getElementById("queue-view-button"),
  historyViewButton: document.getElementById("history-view-button"),
  historyExportButton: document.getElementById("history-export-button"),
  duplicateDialog: document.getElementById("duplicate-request-dialog"),
  castRecoveryDialog: document.getElementById("cast-recovery-dialog"),
  historyExportDialog: document.getElementById("history-export-dialog"),
  ktvRemoteDialog: document.getElementById("ktv-remote-modal"),
  historyExportClose: document.getElementById("history-export-close"),
  historyExportStatus: document.getElementById("history-export-status"),
  historyExportRow: document.getElementById("history-export-row"),
  historyExportSource: document.getElementById("history-export-source"),
  historyExportPageSize: document.getElementById("history-export-page-size"),
  historyExportImageButton: document.getElementById("history-export-image-button"),
  historyExportCsvButton: document.getElementById("history-export-csv-button"),
  appToast: document.getElementById("app-toast"),
  queueList: document.getElementById("queue-list"),
  historyList: document.getElementById("history-list"),
  queueItemTemplate: document.getElementById("queue-item-template"),
  historyItemTemplate: document.getElementById("history-item-template"),
  gatchaTag: document.getElementById("gatcha-tag"),
  gatchaTitle: document.getElementById("gatcha-title"),
};

const historyExportGuard = window.BilikaraExportGuard.createExportGuard([
  elements.historyExportImageButton,
  elements.historyExportCsvButton,
]);

// Android Remote mode on a LAN Host: the App saves a history export through its
// system save window (RemoteExports.kt). The page sends only the export options;
// the App requests the Host itself. A public room has no such bridge.
window.BilikaraRemoteModeExport = (() => {
  const bridge = window.BilikaraRemoteExport;
  if (typeof bridge?.postMessage !== "function") return null;
  const failureKeys = {
    busy: "remoteExport.busy",
    save: "remoteExport.saveFailed",
    picker: "remoteExport.pickerUnavailable",
    target: "remoteExport.targetExists",
    unverifiable: "remoteExport.targetUnverifiable",
  };
  let pending = null;
  let sequence = 0;
  bridge.onmessage = (event) => {
    let result;
    try { result = JSON.parse(event.data); } catch { return; }
    if (!pending || result?.id !== pending.id) return;
    const job = pending;
    pending = null;
    if (result.status === "saved" || result.status === "cancelled") {
      job.resolve(result.status === "saved");
      return;
    }
    job.reject(new Error(result.code === "host" && result.errorMessage
      ? String(result.errorMessage)
      : t(failureKeys[result.code] || "history.exportFailed")));
  };
  return Object.freeze({
    save(format, source, pageSize) {
      if (pending) return Promise.reject(new Error(t("remoteExport.busy")));
      return new Promise((resolve, reject) => {
        const id = `remote-export-${++sequence}`;
        pending = { id, resolve, reject };
        try {
          bridge.postMessage(JSON.stringify({ action: "export", id, format, source, pageSize }));
        } catch (error) {
          pending = null;
          reject(error);
        }
      });
    },
    // Closing the dialog while the Host renders ends the job; nothing is saved.
    cancel() {
      if (!pending) return;
      const job = pending;
      pending = null;
      try { bridge.postMessage(JSON.stringify({ action: "cancel", id: job.id })); } catch { /* page leaving */ }
      job.resolve(false);
    },
  });
})();

function createClientId() {
  // One key per document. A stream that this same live page reopens after the
  // background rebinds to its KTV presence; a replaced document never does.
  // It is also a same-page proof, so it must be cryptographically random;
  // randomUUID is unavailable on plain LAN HTTP, getRandomValues is not.
  if (window.crypto && typeof window.crypto.randomUUID === "function") {
    return window.crypto.randomUUID();
  }
  if (window.crypto && typeof window.crypto.getRandomValues === "function") {
    const bytes = window.crypto.getRandomValues(new Uint8Array(16));
    return `remote-${Array.from(bytes, byte => byte.toString(16).padStart(2, "0")).join("")}`;
  }
  // Not cryptographically random: never offered as a rebinding key.
  return `weak-${Date.now()}-${Math.random().toString(16).slice(2)}`;
}

function clientHeaders(extraHeaders = {}) {
  return {
    "X-Bilikara-Client": state.clientId,
    ...extraHeaders,
  };
}

function localizedBBDownLoginMessage(message) {
  const raw = String(message || "").trim();
  if (!raw) {
    return "";
  }
  if (raw === "请使用哔哩哔哩 App 扫码登录" || raw.includes("扫码登录")) {
    return t("service.scanWithBilibiliApp");
  }
  if (raw === "正在启动 BBDown 登录" || raw.includes("启动 BBDown 登录")) {
    return t("service.startingBBDownLogin");
  }
  if (raw === "BBDown 已登录" || raw === "已登录") {
    return t("service.bbdownLoggedIn");
  }
  if (raw === "BBDown 登录失败，请重试" || raw.includes("登录失败")) {
    return t("service.bbdownLoginFailed");
  }
  if (raw === "未登录") {
    return t("service.notLoggedIn");
  }
  return raw;
}

function localizedApiMessage(message) {
  const raw = String(message || "").trim();
  if (!raw) {
    return "";
  }
  if (["队列已更新，请重新拖动", "队列已更新，请刷新后重试"].includes(raw)) return t("remote.queueChanged");
  if (raw === "歌曲已离开等待队列，请刷新后重试") return t("remote.queueItemMissing");
  // The Host answers in Chinese or English; the page has its own language.
  const known = {
    "该用户已存在": "error.userExists",
    "视频不存在或不可访问": "error.videoMissing",
    "请输入 BV 号、av 号或包含 BV/av 的完整视频链接；请检查视频号或链接": "error.videoLink",
    "Cannot connect to YouTube; check network access": "error.youtubeUnreachable",
    "Cannot connect to YouTube player API": "error.youtubeUnreachable",
    "Trusted distribution aria2 packages unavailable": "error.aria2Missing",
    "请先在 Host 设置中登录 Bilibili": "error.loginOnHost",
    "卡池是空的，请在「自定义卡池」中选择来源": "gatcha.poolEmpty",
  }[raw];
  if (known) return t(known, { desktop: t("service.title"), phone: t("mobile.me"), name: t("gatcha.poolConfig") });
  if (/^获取视频信息失败/.test(raw)) return t("error.videoInfoFailed");
  const users = /^最多只能添加 (\d+) 个用户$/.exec(raw);
  if (users) return t("error.tooManyUsers", { count: users[1] });
  if (raw === "投屏正在恢复连接") return t("castRecovery.title");
  if (raw === "共享曲库暂时不可用") return t("gatcha.catalogUnavailable");
  if (raw === "这个范围暂时没有歌曲") return t("gatcha.scopeEmpty");
  if (raw === "Invalid YouTube video link") return t("request.youtubeInvalid");
  if (raw === "Multiple YouTube videos found; paste one video link") return t("request.youtubeMultiple");
  const refusal = globalThis.BilikaraPartSelector?.hostMessage?.(raw);
  if (refusal) return refusal;
  const bbdownMessage = localizedBBDownLoginMessage(raw);
  if (bbdownMessage && bbdownMessage !== raw) {
    return bbdownMessage;
  }
  const gatchaMessage = localizedGatchaTaskMessage(raw);
  if (gatchaMessage && gatchaMessage !== raw) {
    return gatchaMessage;
  }
  // A status code alone does not say that a download was refused.
  const cacheMessage = /HTTP \d{3}/.test(raw) && !raw.startsWith("缓存失败") ? "" : localizedCacheMessage(raw);
  if (cacheMessage && cacheMessage !== raw) {
    return cacheMessage;
  }
  return raw;
}

// The Host words its failures in Chinese. Elsewhere an unlisted one is
// replaced by the general sentence.
function nativeFailureText(error, fallback) {
  // A desktop shell names the step that failed in front of the sentence: "[write_file] …".
  const raw = window.BilikaraExportDownload.normalizedErrorMessage(error, fallback).replace(/^\[[a-z_]+\]\s*/, "");
  const text = localizedApiMessage(raw);
  return text === raw && state.language !== "zh" && /[\u4e00-\u9fff]/.test(raw) ? fallback : text;
}

function renderOwnerBadgeLabel(element, ownerName) {
  const normalized = String(ownerName || "").trim();
  element.replaceChildren();
  if (!normalized) {
    element.removeAttribute("aria-label");
    return;
  }
  const badge = document.createElement("span");
  badge.className = "owner-badge";
  badge.textContent = t("owner.badge");
  badge.setAttribute("aria-hidden", "true");
  const name = document.createElement("span");
  name.className = "owner-badge-name";
  name.textContent = normalized;
  element.append(badge, name);
  element.setAttribute("aria-label", t("owner.tooltip", { name: normalized }));
}

function requesterBadgeText(requesterName) {
  const normalized = String(requesterName || "").trim();
  return normalized ? t("request.requesterBadge", { name: normalized }) : "";
}

function renderListRequester(node, name, userId) {
  if (!node) return;
  if (window.BilikaraMediaList) {
    window.BilikaraMediaList.renderRequester(node, name, t, userId);
  } else {
    const label = requesterBadgeText(name);
    node.textContent = label;
    node.classList.toggle("hidden", !label);
  }
}

function ownerLineText(ownerName) {
  return String(ownerName || "").trim();
}

function selectedRequesterName() {
  return state.remoteIdentity.registered ? String(state.remoteIdentity.name || "").trim() : "";
}

function readLocalString(key, fallbackValue) {
  try {
    const rawValue = window.localStorage?.getItem(key);
    return rawValue == null ? fallbackValue : String(rawValue);
  } catch {
    return fallbackValue;
  }
}

function writeLocalPreference(key, value) {
  try {
    window.localStorage?.setItem(key, String(value));
  } catch {
    // Ignore storage failures and keep runtime behavior working.
  }
}

function normalizeLanguage(value) {
  const normalized = String(value || "").trim().toLowerCase();
  if (normalized === "cn" || normalized === "zh-cn" || normalized === "zh_hans" || normalized === "zh-hans") {
    return "zh";
  }
  if (normalized === "jp" || normalized === "ja-jp") {
    return "ja";
  }
  if (normalized === "en" || normalized === "ja" || normalized === "zh") {
    return normalized;
  }
  return "zh";
}

function t(key, replacements = {}) {
  const fallbackLanguage = state.translations.defaultLanguage || "zh";
  const languages = state.translations.languages || {};
  const activeMessages = languages[state.language] || {};
  const fallbackMessages = languages[fallbackLanguage] || {};
  const source = Object.prototype.hasOwnProperty.call(activeMessages, key)
    ? activeMessages[key]
    : fallbackMessages[key] || key;
  // "{count|song|songs}" picks the word for a counted noun.
  return String(source).replace(/\{(\w+)\|([^|{}]*)\|([^|{}]*)\}/g, (match, name, one, other) => (
    Number(replacements[name]) === 1 ? one : other
  )).replace(/\{([a-zA-Z0-9_]+)\}/g, (match, name) => (
    Object.prototype.hasOwnProperty.call(replacements, name) ? String(replacements[name]) : match
  ));
}

function activeLocale() {
  if (state.language === "en") {
    return "en-US";
  }
  if (state.language === "ja") {
    return "ja-JP";
  }
  return "zh-CN";
}

const { writeLabel } = window.BilikaraExportGuard;

function setTextContent(element, key, replacements = {}) {
  if (!element) {
    return;
  }
  writeLabel(element, t(key, replacements));
}

function setElementAttribute(element, attribute, key, replacements = {}) {
  if (!element) {
    return;
  }
  element.setAttribute(attribute, t(key, replacements));
}

function setElementTitle(element, key, replacements = {}) {
  setElementAttribute(element, "title", key, replacements);
}

function applyStaticI18n(root = document) {
  root.querySelectorAll("[data-i18n]").forEach((element) => {
    const text = t(element.dataset.i18n);
    if (window.BilikaraHelpText && element.closest(".remote-tooltip-bubble")) window.BilikaraHelpText.fill(element, text);
    else setTextContent(element, element.dataset.i18n);
  });
  root.querySelectorAll("[data-i18n-placeholder]").forEach((element) => {
    setElementAttribute(element, "placeholder", element.dataset.i18nPlaceholder);
  });
  root.querySelectorAll("[data-i18n-title]").forEach((element) => {
    setElementTitle(element, element.dataset.i18nTitle);
  });
  root.querySelectorAll("[data-i18n-aria-label]").forEach((element) => {
    setElementAttribute(element, "aria-label", element.dataset.i18nAriaLabel);
  });
  // Localize resident step controls even while the ear-monitor panel is hidden
  // or unavailable. Keep the original nodes and their pending/disabled state.
  root.querySelectorAll("[data-ear-lead-step]").forEach((button) => {
    const delta = Number(button.dataset.earLeadStep);
    setElementAttribute(button, "aria-label", delta < 0 ? "earMonitor.later" : "earMonitor.earlier", { ms: Math.abs(delta) });
  });
  root.querySelectorAll("[data-i18n-alt]").forEach((element) => {
    setElementAttribute(element, "alt", element.dataset.i18nAlt);
  });
  root.querySelectorAll("[data-duration-seconds]").forEach((node) => {
    const seconds = Number(node.dataset.durationSeconds);
    node.textContent = seconds > 0 ? formatPlaybackClockSeconds(seconds) : t("player.durationUnknown");
  });
  root.querySelectorAll("[data-rating-score]").forEach((node) => {
    node.setAttribute("aria-label", t("rating.scoreAria", { score: Number(node.dataset.ratingScore) }));
  });
  document.documentElement.lang = state.language === "zh" ? "zh-CN" : state.language;
  document.title = t("document.remoteTitle");
  if (state.translations.languages?.[state.language]) {
    window.BilikaraRemoteTransport?.localize?.(t, applyStaticI18n);
  }
}

function renderLanguageSwitch() {
  elements.languageSwitch?.querySelectorAll("button[data-language]").forEach((button) => {
    button.classList.toggle("active", normalizeLanguage(button.dataset.language) === state.language);
  });
}

function invalidateLanguageSensitiveRenderCache() {
  state.remoteAccessRenderSignature = "";
  state.sourcesFollowBrowseRenderSignature = "";
  state.favlistBrowseRenderSignature = "";
  state.listHeaderRenderSignature = "";
  state.queueRenderSignature = "";
  state.historyRenderSignature = "";
  state.playerControlsRenderSignature = "";
  state.currentNowPlayingSignature = "";
}

function setLanguage(language) {
  const nextLanguage = normalizeLanguage(language);
  if (state.language === nextLanguage) {
    renderLanguageSwitch();
    renderRemoteConnectionStatus();
    return;
  }
  state.language = nextLanguage;
  writeLocalPreference(storageKeys.language, nextLanguage);
  invalidateLanguageSensitiveRenderCache();
  applyStaticI18n();
  window.BilikaraCatalogCategories?.syncPoolBalance(elements.poolConfigSheet, t);
  renderBindingAccordion();
  renderLanguageSwitch();
  renderRemoteConnectionStatus();
  if (state.data) {
    render();
  }
  // A pending request owns its button; the cards follow once it settles.
  syncBilikaraSearchView();
  localizeLocalSearchResults();
  renderCategoryBrowseView();
  renderD1BrowseView("name");
  renderD1BrowseView("artist");
  renderSourcesFollowBrowse();
  renderFavlistBrowse();
}

function applyTheme(theme) {
  const nextTheme = normalizeTheme(theme);
  state.theme = nextTheme;
  document.documentElement.setAttribute("data-theme", nextTheme);
  // Phone browsers color their own bar from this.
  document.querySelector('meta[name="theme-color"]')?.setAttribute("content",
    getComputedStyle(document.documentElement).getPropertyValue("--bg-top").trim());
  writeLocalPreference(storageKeys.theme, nextTheme);
  renderThemeSwitch();
}

function normalizeTheme(theme) {
  return theme === "dark" || theme === "blue" ? theme : "light";
}

function renderThemeSwitch() {
  elements.themeSwitch?.querySelectorAll("button[data-theme]").forEach((button) => {
    button.classList.toggle("active", button.dataset.theme === state.theme);
  });
}

async function fetchTranslations() {
  for (let attempt = 0; attempt < 3; attempt += 1) {
    if (attempt) await new Promise((resolve) => setTimeout(resolve, 1000 * attempt));
    // Only the wait for an answer is limited: a slow file still arrives whole.
    const unanswered = new AbortController(), limit = setTimeout(() => unanswered.abort(), 5000);
    try {
      const response = await fetch("/i18n.json", { cache: "no-store", signal: unanswered.signal });
      clearTimeout(limit);
      if (response.ok) return await response.json();
    } catch { /* asked again below */ } finally { clearTimeout(limit); }
  }
  return {};
}

async function loadTranslations(waited = 0) {
  state.language = normalizeLanguage(readLocalString(storageKeys.language, state.language));
  state.translations = await fetchTranslations();
  state.translationsLoaded = true;
  const loaded = Boolean(state.translations.languages);
  // Without the words the markup keeps its own until the file arrives.
  if (loaded) applyStaticI18n();
  else {
    const wait = Math.min(60000, waited * 2 || 5000);
    setTimeout(() => { void loadTranslations(wait); }, wait);
  }
  globalThis.BilikaraFirstPaint?.ready();
  renderLanguageSwitch();
  if (loaded && waited) {
    invalidateLanguageSensitiveRenderCache();
    renderBindingAccordion();
    if (state.data) render();
  }
}

function isEditableElement(element) {
  return element instanceof HTMLElement
    && (
      element.tagName === "INPUT"
      || element.tagName === "TEXTAREA"
      || element.tagName === "SELECT"
      || element.isContentEditable
    );
}

function blurActiveEditableElement() {
  const activeElement = document.activeElement;
  if (!isEditableElement(activeElement) || typeof activeElement.blur !== "function") {
    return;
  }
  activeElement.blur();
}

function closeOpenMenus({ restoreFocus = false } = {}) {
  const trigger = restoreFocus && document.querySelector(
    ':is(.queue-actions-wrap, .history-actions-wrap) > .menu-toggle[aria-expanded="true"]',
  );
  document.querySelectorAll(".menu-content").forEach((menu) => {
    menu.classList.add("hidden");
    window.BilikaraMediaList?.trackActions(menu, false);
    menu.parentElement.querySelector('[data-action="toggle-menu"]')?.setAttribute("aria-expanded", "false");
  });
  state.openQueueMenuId = null;
  state.openHistoryMenuId = null;
  trigger?.focus?.({ preventScroll: true });
}

function isAppleTabletClient() {
  const userAgent = String(window.navigator?.userAgent || "");
  if (/iPad/i.test(userAgent)) {
    return true;
  }
  return window.navigator?.platform === "MacIntel" && Number(window.navigator?.maxTouchPoints || 0) > 1;
}

function currentViewportScale() {
  const scale = Number(window.visualViewport?.scale || 1);
  return Number.isFinite(scale) && scale > 0 ? scale : 1;
}

function clearViewportScaleResetTimers() {
  state.viewportScaleResetTimers.forEach((timerId) => {
    window.clearTimeout(timerId);
  });
  state.viewportScaleResetTimers = [];
}

function forceViewportScaleReset(force = false) {
  if (!isAppleTabletClient() || isEditableElement(document.activeElement) || document.hidden) {
    return;
  }
  const viewportMeta = elements.viewportMeta;
  if (!viewportMeta) {
    return;
  }
  const currentScale = currentViewportScale();
  if (!force && currentScale <= 1.01) {
    return;
  }

  const baseContent = viewportMeta.dataset.baseContent || viewportMeta.getAttribute("content") || "";
  if (!baseContent) {
    return;
  }

  viewportMeta.dataset.baseContent = baseContent;
  viewportMeta.setAttribute("content", `${baseContent}, maximum-scale=1, user-scalable=no`);

  window.requestAnimationFrame(() => {
    window.requestAnimationFrame(() => {
      viewportMeta.setAttribute("content", baseContent);
    });
  });
}

function scheduleViewportScaleReset(force = false) {
  if (!isAppleTabletClient()) {
    return;
  }
  clearViewportScaleResetTimers();
  state.viewportScaleResetTimers = viewportScaleResetDelaysMs.map((delayMs) => (
    window.setTimeout(() => {
      forceViewportScaleReset(force);
    }, delayMs)
  ));
}

function normalizeRemoteRequestView(value, fallback = "quick") {
  const candidate = String(value || "").trim().toLowerCase();
  return ["quick", "search", "discover", "sources"].includes(candidate)
    ? candidate
    : fallback;
}

function normalizeRemoteSearchMode(value, fallback = "shared") {
  const candidate = String(value || "").trim().toLowerCase();
  return candidate === "shared" || candidate === "local" ? candidate : fallback;
}

function normalizeRemoteDiscoverMode(value, fallback = "categories") {
  const candidate = String(value || "").trim().toLowerCase();
  return ["categories", "name", "artist"].includes(candidate) ? candidate : fallback;
}

function normalizeRemoteSourcesMode(value, fallback = "uids") {
  const candidate = String(value || "").trim().toLowerCase();
  return candidate === "uids" || candidate === "favorites" ? candidate : fallback;
}

function setRemoteTabPanelVisibility(panel, visible) {
  if (!panel) {
    return;
  }
  panel.hidden = !visible;
  panel.inert = !visible;
  panel.setAttribute("aria-hidden", String(!visible));
}

function syncRemoteRequestPanelSizeTier() {
  if (!elements.requestPanel) {
    return;
  }
  let tier = "compact";
  if (state.remoteRequestView === "quick") {
    tier = "compact";
  } else if (["discover", "sources"].includes(state.remoteRequestView)) {
    // Keep the browsing workspace steady through category/owner/folder navigation.
    tier = "browse-deep";
  } else {
    const activePanel = Array.from(elements.remoteRequestViewPanels || [])
      .find((panel) => !panel.hidden && !panel.inert);
    const visibleResults = Array.from(activePanel?.querySelectorAll?.(".search-result-item") || [])
      .filter((item) => !item.closest("[hidden], .hidden"));
    if (visibleResults.length) {
      tier = "browse-deep";
    }
  }
  if (elements.requestPanel.dataset.requestSize !== tier) {
    elements.requestPanel.dataset.requestSize = tier;
  }
}

function syncRemoteSearchModeSelection() {
  window.BilikaraBrowseSearch?.primary(elements.searchForm, {translate:t});
  window.BilikaraBrowseSearch?.primary(elements.sharedSearchForm, {translate:t});
  const activeMode = normalizeRemoteSearchMode(state.remoteSearchMode);
  state.remoteSearchMode = activeMode;
  elements.remoteSearchModeButtons?.forEach((button) => {
    const mode = normalizeRemoteSearchMode(button.dataset.remoteSearchMode, "");
    const selected = mode === activeMode;
    button.setAttribute("aria-selected", String(selected));
    button.tabIndex = selected ? 0 : -1;
  });
  elements.remoteSearchModePanels?.forEach((panel) => {
    setRemoteTabPanelVisibility(
      panel,
      panel.dataset.remoteSearchPanel === activeMode,
    );
  });
  globalThis.BilikaraLocalVideos?.current?.show();
}

function syncRemoteDiscoverModeSelection() {
  const activeMode = normalizeRemoteDiscoverMode(state.remoteDiscoverMode);
  state.remoteDiscoverMode = activeMode;
  elements.remoteDiscoverModeButtons?.forEach((button) => {
    const mode = normalizeRemoteDiscoverMode(button.dataset.remoteDiscoverMode, "");
    const selected = mode === activeMode;
    button.setAttribute("aria-selected", String(selected));
    button.tabIndex = selected ? 0 : -1;
  });
  elements.remoteDiscoverModePanels?.forEach((panel) => {
    setRemoteTabPanelVisibility(
      panel,
      panel.dataset.remoteDiscoverPanel === activeMode,
    );
  });
  if (activeMode === "categories") {
    renderCategoryBrowseView();
  } else {
    renderD1BrowseView(activeMode);
  }
}

function syncRemoteSourcesModeSelection() {
  const activeMode = normalizeRemoteSourcesMode(state.remoteSourcesMode);
  state.remoteSourcesMode = activeMode;
  elements.remoteSourcesModeButtons?.forEach((button) => {
    const mode = normalizeRemoteSourcesMode(button.dataset.remoteSourcesMode, "");
    const selected = mode === activeMode;
    button.setAttribute("aria-selected", String(selected));
    button.tabIndex = selected ? 0 : -1;
  });
  elements.remoteSourcesModePanels?.forEach((panel) => {
    setRemoteTabPanelVisibility(
      panel,
      panel.dataset.remoteSourcesPanel === activeMode,
    );
  });
  if (activeMode === "uids") {
    renderSourcesFollowBrowse();
  } else {
    renderFavlistBrowse();
  }
}

function ensureActiveRemoteSourcesLoaded() {
  const activeMode = normalizeRemoteSourcesMode(state.remoteSourcesMode);
  if (activeMode === "uids" && !state.followBrowseData && !state.followBrowseLoading) {
    void loadFollowBrowse({ uid: "", query: "" });
  } else if (activeMode === "favorites" && !state.favlistBrowseData && !state.favlistBrowseLoading) {
    void loadFavlistBrowse({ folderId: "", query: "" });
  }
}

function revealRemoteTab(button, { instant = false } = {}) {
  if (!button || typeof button.scrollIntoView !== "function") {
    return;
  }
  const reducedMotion = window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches;
  button.scrollIntoView({
    behavior: instant || reducedMotion ? "auto" : "smooth",
    block: "nearest",
    inline: "nearest",
  });
}

function closeRequestDetailForNavigation() {
  if (!searchDetailController?.isOpen?.()) {
    return;
  }
  searchDetailController.close({
    immediate: true,
    restoreFocus: false,
    reason: "navigation",
  });
  state.activeRequestDetailOwner = "";
}

function remoteRequestSecondaryTablist(view) {
  if (view === "search") {
    return elements.remoteSearchModeButtons?.[0]?.closest(".remote-search-mode-tabs") || null;
  }
  if (view === "discover") {
    return elements.remoteDiscoverModeButtons?.[0]?.closest(".remote-discover-mode-tabs") || null;
  }
  if (view === "sources") {
    return elements.remoteSourcesModeButtons?.[0]?.closest(".remote-sources-mode-tabs") || null;
  }
  return null;
}

function remoteRequestSecondaryHome(view) {
  if (view === "search") {
    return elements.remoteSearchToolbar;
  }
  if (view === "discover") {
    return elements.remoteDiscoverToolbar;
  }
  if (view === "sources") {
    return elements.remoteSourcesToolbar;
  }
  return null;
}

function selectedRemoteRequestSecondaryTab(view) {
  if (view === "search") {
    return Array.from(elements.remoteSearchModeButtons || [])
      .find((button) => button.dataset.remoteSearchMode === state.remoteSearchMode) || null;
  }
  if (view === "discover") {
    return Array.from(elements.remoteDiscoverModeButtons || [])
      .find((button) => button.dataset.remoteDiscoverMode === state.remoteDiscoverMode) || null;
  }
  if (view === "sources") {
    return Array.from(elements.remoteSourcesModeButtons || [])
      .find((button) => button.dataset.remoteSourcesMode === state.remoteSourcesMode) || null;
  }
  return null;
}

function restoreRemoteRequestSecondaryTablists(exceptView = "") {
  ["search", "discover", "sources"].forEach((view) => {
    if (view === exceptView) {
      return;
    }
    const tablist = remoteRequestSecondaryTablist(view);
    const home = remoteRequestSecondaryHome(view);
    if (tablist && home && tablist.parentElement !== home) {
      home.append(tablist);
    }
  });
}

function syncRemoteRequestTabPresentation() {
  if (
    !elements.remoteRequestPrimaryTabs
    || !elements.remoteRequestSecondaryNav
    || !elements.remoteRequestSecondarySlot
  ) {
    return;
  }
  const activeView = normalizeRemoteRequestView(state.remoteRequestView);
  const expanded = activeView !== "quick";
  const activeTablist = expanded ? remoteRequestSecondaryTablist(activeView) : null;
  const activeHome = expanded ? remoteRequestSecondaryHome(activeView) : null;
  const canExpand = Boolean(activeTablist && activeHome && elements.remoteRequestSecondarySlot);

  const navigation = elements.remoteRequestPrimaryTabs.parentElement;
  navigation.dataset.activeView = activeView;

  state.remoteRequestTabsExpanded = expanded && canExpand;
  if (!state.remoteRequestTabsExpanded) {
    restoreRemoteRequestSecondaryTablists();
    elements.remoteRequestPrimaryTabs.classList.remove("hidden");
    elements.remoteRequestPrimaryTabs.hidden = false;
    elements.remoteRequestPrimaryTabs.inert = false;
    elements.remoteRequestPrimaryTabs.setAttribute("aria-hidden", "false");
    elements.remoteRequestSecondaryNav.classList.add("hidden");
    elements.remoteRequestSecondaryNav.hidden = true;
    elements.remoteRequestSecondaryNav.inert = true;
    elements.remoteRequestSecondaryNav.setAttribute("aria-hidden", "true");
    elements.remoteRequestSecondaryNav.removeAttribute("data-view");
    return;
  }

  restoreRemoteRequestSecondaryTablists(activeView);
  if (activeTablist.parentElement !== elements.remoteRequestSecondarySlot) {
    elements.remoteRequestSecondarySlot.append(activeTablist);
  }
  elements.remoteRequestPrimaryTabs.classList.add("hidden");
  elements.remoteRequestPrimaryTabs.hidden = true;
  elements.remoteRequestPrimaryTabs.inert = true;
  elements.remoteRequestPrimaryTabs.setAttribute("aria-hidden", "true");
  elements.remoteRequestSecondaryNav.classList.remove("hidden");
  elements.remoteRequestSecondaryNav.hidden = false;
  elements.remoteRequestSecondaryNav.inert = false;
  elements.remoteRequestSecondaryNav.setAttribute("aria-hidden", "false");
  elements.remoteRequestSecondaryNav.dataset.view = activeView;
}

function collapseRemoteRequestSecondaryNavigation({ focus = true } = {}) {
  activateRemoteRequestView("quick", { focusTab: focus });
}

function syncRemoteRequestViewSelection() {
  const activeView = normalizeRemoteRequestView(state.remoteRequestView);
  state.remoteRequestView = activeView;
  if (elements.remoteShell) {
    elements.remoteShell.dataset.remoteRequestView = activeView;
  }
  elements.remoteRequestViewButtons?.forEach((button) => {
    const view = normalizeRemoteRequestView(button.dataset.remoteRequestView, "");
    const selected = view === activeView;
    button.hidden = false;
    button.inert = false;
    button.setAttribute("aria-hidden", "false");
    button.setAttribute("aria-selected", String(selected));
    button.tabIndex = selected ? 0 : -1;
  });
  elements.remoteRequestViewPanels?.forEach((panel) => {
    setRemoteTabPanelVisibility(
      panel,
      panel.dataset.remoteRequestPanel === activeView,
    );
  });
  syncRemoteSearchModeSelection();
  syncRemoteDiscoverModeSelection();
  syncRemoteSourcesModeSelection();
  syncRemoteRequestTabPresentation();
  syncRemoteRequestPanelSizeTier();
}

function animateRemoteRequestEntry(panel) {
  if (!panel || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
  panel.getAnimations?.().forEach((animation) => animation.cancel());
  panel.animate?.([{ opacity: 0.6 }, { opacity: 1 }], { duration: 180, easing: "ease-out" });
}

function activateRemoteRequestView(
  view,
  { focusTab = false, focusSecondary = false, enter = true } = {},
) {
  const nextView = normalizeRemoteRequestView(view, "");
  if (!nextView) {
    return false;
  }
  const changed = state.remoteRequestView !== nextView;
  if (changed) {
    closeRequestDetailForNavigation();
  }
  state.remoteRequestView = nextView;
  try { window.sessionStorage?.setItem("bilikara.remote.requestView", nextView); } catch { /* Optional view memory. */ }
  syncRemoteRequestViewSelection();
  if (changed && enter) {
    animateRemoteRequestEntry(Array.from(elements.remoteRequestViewPanels || []).find((panel) => !panel.hidden));
    animateRemoteRequestEntry(state.remoteRequestTabsExpanded ? elements.remoteRequestSecondaryNav : elements.remoteRequestPrimaryTabs);
  }
  if (nextView === "sources") {
    ensureActiveRemoteSourcesLoaded();
  }
  const selectedTab = Array.from(elements.remoteRequestViewButtons || [])
    .find((button) => button.dataset.remoteRequestView === nextView);
  const secondaryTab = state.remoteRequestTabsExpanded
    ? selectedRemoteRequestSecondaryTab(nextView)
    : null;
  revealRemoteTab(secondaryTab || selectedTab);
  if (focusSecondary && secondaryTab) {
    secondaryTab.focus({ preventScroll: true });
  } else if (focusTab && !selectedTab?.hidden) {
    selectedTab?.focus({ preventScroll: true });
  }
  return changed;
}

function activateRemoteSearchMode(mode, { focusTab = false } = {}) {
  const nextMode = normalizeRemoteSearchMode(mode, "");
  if (!nextMode) {
    return false;
  }
  const changed = state.remoteSearchMode !== nextMode;
  if (changed) {
    closeRequestDetailForNavigation();
  }
  state.remoteSearchMode = nextMode;
  syncRemoteSearchModeSelection();
  if (changed) animateRemoteRequestEntry(Array.from(elements.remoteSearchModePanels || []).find((panel) => !panel.hidden));
  const selectedTab = Array.from(elements.remoteSearchModeButtons || [])
    .find((button) => button.dataset.remoteSearchMode === nextMode);
  revealRemoteTab(selectedTab);
  if (focusTab) {
    selectedTab?.focus({ preventScroll: true });
  }
  return changed;
}

function activateRemoteDiscoverMode(mode, { focusTab = false } = {}) {
  const nextMode = normalizeRemoteDiscoverMode(mode, "");
  if (!nextMode) {
    return false;
  }
  const changed = state.remoteDiscoverMode !== nextMode;
  if (changed) {
    closeRequestDetailForNavigation();
  }
  state.remoteDiscoverMode = nextMode;
  syncRemoteDiscoverModeSelection();
  if (changed) animateRemoteRequestEntry(Array.from(elements.remoteDiscoverModePanels || []).find((panel) => !panel.hidden));
  const selectedTab = Array.from(elements.remoteDiscoverModeButtons || [])
    .find((button) => button.dataset.remoteDiscoverMode === nextMode);
  revealRemoteTab(selectedTab);
  if (focusTab) {
    selectedTab?.focus({ preventScroll: true });
  }
  return changed;
}

function activateRemoteSourcesMode(mode, { focusTab = false } = {}) {
  const nextMode = normalizeRemoteSourcesMode(mode, "");
  if (!nextMode) {
    return false;
  }
  const changed = state.remoteSourcesMode !== nextMode;
  if (changed) {
    closeRequestDetailForNavigation();
  }
  state.remoteSourcesMode = nextMode;
  syncRemoteSourcesModeSelection();
  if (changed) animateRemoteRequestEntry(Array.from(elements.remoteSourcesModePanels || []).find((panel) => !panel.hidden));
  ensureActiveRemoteSourcesLoaded();
  const selectedTab = Array.from(elements.remoteSourcesModeButtons || [])
    .find((button) => button.dataset.remoteSourcesMode === nextMode);
  revealRemoteTab(selectedTab);
  if (focusTab) {
    selectedTab?.focus({ preventScroll: true });
  }
  return changed;
}

function handleRemoteHorizontalTabKeydown(event, values, currentValue, activate) {
  const currentIndex = Math.max(0, values.indexOf(currentValue));
  let targetIndex = null;
  if (event.key === "ArrowRight") {
    targetIndex = (currentIndex + 1) % values.length;
  } else if (event.key === "ArrowLeft") {
    targetIndex = (currentIndex - 1 + values.length) % values.length;
  } else if (event.key === "Home") {
    targetIndex = 0;
  } else if (event.key === "End") {
    targetIndex = values.length - 1;
  } else {
    return false;
  }
  event.preventDefault();
  activate(values[targetIndex], { focusTab: true });
  return true;
}

function handleRemoteRequestTabKeydown(event) {
  return handleRemoteHorizontalTabKeydown(
    event,
    ["quick", "search", "discover", "sources"],
    String(event.currentTarget?.dataset?.remoteRequestView || ""),
    activateRemoteRequestView,
  );
}

function handleRemoteSearchModeTabKeydown(event) {
  return handleRemoteHorizontalTabKeydown(
    event,
    ["shared", "local"],
    String(event.currentTarget?.dataset?.remoteSearchMode || ""),
    activateRemoteSearchMode,
  );
}

function handleRemoteDiscoverModeTabKeydown(event) {
  return handleRemoteHorizontalTabKeydown(
    event,
    ["categories", "name", "artist"],
    String(event.currentTarget?.dataset?.remoteDiscoverMode || ""),
    activateRemoteDiscoverMode,
  );
}

function handleRemoteSourcesModeTabKeydown(event) {
  return handleRemoteHorizontalTabKeydown(
    event,
    ["uids", "favorites"],
    String(event.currentTarget?.dataset?.remoteSourcesMode || ""),
    activateRemoteSourcesMode,
  );
}

function hydrateLocalPreferences() {
  try {
    state.remoteRequestView = normalizeRemoteRequestView(window.sessionStorage?.getItem("bilikara.remote.requestView"));
  } catch { /* New page sessions default to Quick. */ }
  // Hydrate and apply theme
  state.theme = normalizeTheme(readLocalString(storageKeys.theme, state.theme));
  applyTheme(state.theme);
}

function remoteConnectionStatusKey(phase = state.remoteConnectionPhase) {
  if (phase === "connected") {
    return "remote.connectionConnected";
  }
  if (phase === "reconnecting") {
    return "remote.connectionReconnecting";
  }
  if (phase === "offline") {
    return "remote.connectionOffline";
  }
  return "remote.connectionConnecting";
}

function normalizeRemoteConnectionPhase(phase) {
  return phase === "connected"
    || phase === "reconnecting"
    || phase === "offline"
    ? phase
    : "connecting";
}

function syncRemoteConnectionIndicatorNode(indicator, phase) {
  if (!indicator) {
    return;
  }
  const normalizedPhase = normalizeRemoteConnectionPhase(phase);
  if (indicator.dataset.connectionPhase === normalizedPhase) {
    return;
  }
  indicator.dataset.connectionPhase = normalizedPhase;
  indicator.classList.remove("is-ready", "is-failed", "is-loading", "is-pending");
  if (normalizedPhase === "connected") {
    indicator.classList.add("is-ready");
    indicator.textContent = "";
  } else if (normalizedPhase === "offline") {
    indicator.classList.add("is-failed");
    indicator.textContent = "";
  } else {
    indicator.classList.add("is-loading");
    indicator.textContent = "";
  }
}

function syncRemoteConnectionIndicator(phase) {
  const normalizedPhase = normalizeRemoteConnectionPhase(phase);
  syncRemoteConnectionIndicatorNode(elements.remoteConnectionIndicator, normalizedPhase);
}

function renderRemoteConnectionStatus() {
  if (state.lanDisplaySuspended) return;
  const phase = normalizeRemoteConnectionPhase(state.remoteConnectionPhase);
  const statusText = t(remoteConnectionStatusKey(phase));
  if (elements.menuReconnect) {
    const busy = Boolean(state.finishManualReconnect);
    const transport = window.BilikaraRemoteTransport;
    const supported = transport?.mode !== "internet" || typeof transport.reconnectNow === "function";
    elements.menuReconnect.hidden = !supported || !(busy || phase === "offline" || phase === "reconnecting");
    for (const button of [elements.menuReconnect, elements.issueReconnect]) {
      if (!button) continue;
      button.disabled = busy;
      if (busy) button.setAttribute("aria-busy", "true");
      else button.removeAttribute("aria-busy");
      button.dataset.i18n = busy ? "remote.reconnecting" : state.lanRecoveryFailed ? "remoteMode.retry" : "remote.reconnect";
      setTextContent(button, button.dataset.i18n);
    }
    if (state.toastOffersReconnect) {
      if (phase === "connected" && !busy) setAppMessage("");
      else if (state.lanRecoveryFailed) setTextContent(elements.toastMessage, "remote.resumeLanFailed");
      else if (state.remoteOfflineToast) setTextContent(elements.toastMessage, "remote.connectionOfflineToast");
    }
  }
  syncRemoteConnectionIndicator(phase);
  setTextContent(elements.remoteConnectionStatusValue, remoteConnectionStatusKey(phase));
  if (elements.remoteConnectionStatusValue) elements.remoteConnectionStatusValue.dataset.phase = phase;
  if (elements.remoteMenuToggle) {
    elements.remoteMenuToggle.setAttribute("aria-label", t("remote.menuLabel", { status: statusText }));
  }
}

function setRemoteConnectionPhase(phase) {
  const nextPhase = normalizeRemoteConnectionPhase(phase);
  if (state.remoteConnectionPhase === nextPhase) {
    return false;
  }
  if (nextPhase !== "connected" && typeof freezeCurrentPlaybackClock === "function") {
    freezeCurrentPlaybackClock();
  } else {
    state.currentPlaybackClockSignature = "";
  }
  state.remoteConnectionPhase = nextPhase;
  setRemoteEarMonitorConnected(nextPhase === "connected");
  globalThis.BilikaraPlayStats?.connection(nextPhase === "connected");
  renderRemoteConnectionStatus();
  return true;
}

function setRemoteMenuOpen(open, { restoreFocus = false } = {}) {
  const nextOpen = Boolean(open);
  state.remoteMenuOpen = nextOpen;
  elements.remoteMenuPanel?.classList.toggle("hidden", !nextOpen);
  elements.remoteMenuToggle?.setAttribute("aria-expanded", String(nextOpen));
  if (nextOpen) {
    renderRemoteAccess(state.data?.remote_access);
    syncRemoteMenuBounds();
  }
  if (!nextOpen) {
    setRemoteQrSectionOpen(false);
    setRemoteSettingsSectionOpen(false);
    if (typeof closeRemoteContextualInfo === "function") {
      closeRemoteContextualInfo();
    }
    if (restoreFocus && typeof elements.remoteMenuToggle?.focus === "function") {
      elements.remoteMenuToggle.focus({ preventScroll: true });
    }
  }
}

function setRemoteQrSectionOpen(open) {
  state.remoteQrSectionOpen = Boolean(open);
  elements.remoteQrContent?.classList.toggle("hidden", !state.remoteQrSectionOpen);
  elements.remoteQrToggle?.setAttribute("aria-expanded", String(state.remoteQrSectionOpen));
  elements.remoteQrToggle?.classList.toggle("is-expanded", state.remoteQrSectionOpen);
  if (open && document.documentElement.dataset.nativeHost === "true") loadNativeRemoteAccess();
  syncRemoteMenuBounds();
}

let nativeRemoteAccess = null;
let nativeRemoteAccessLoading = false;
async function loadNativeRemoteAccess() {
  if (nativeRemoteAccessLoading) return;
  if (nativeRemoteAccess) { renderRemoteAccess(nativeRemoteAccess); return; }
  nativeRemoteAccessLoading = true;
  try {
    const response = await fetch("/api/remote-access", {headers:clientHeaders(), cache:"no-store"});
    const payload = await response.json();
    if (!response.ok || !payload.ok) throw new Error(t("remote.qrFailed"));
    nativeRemoteAccess = payload.data;
    renderRemoteAccess(nativeRemoteAccess);
  } catch {
    elements.remotePopoverQrPlaceholder.textContent = t("remote.qrFailed");
  } finally { nativeRemoteAccessLoading = false; }
}

function setRemoteSettingsSectionOpen(open) {
  state.remoteSettingsSectionOpen = Boolean(open);
  elements.remoteSettingsContent?.classList.toggle("hidden", !state.remoteSettingsSectionOpen);
  elements.remoteSettingsToggle?.setAttribute("aria-expanded", String(state.remoteSettingsSectionOpen));
  elements.remoteSettingsToggle?.classList.toggle("is-expanded", state.remoteSettingsSectionOpen);
  syncRemoteMenuBounds();
}

function syncRemoteMenuBounds() {
  const panel = elements.remoteMenuPanel;
  if (!state.remoteMenuOpen || !panel) return;
  const viewport = window.visualViewport;
  const bottom = (viewport?.offsetTop || 0) + (viewport?.height || window.innerHeight);
  const top = panel.getBoundingClientRect().top;
  panel.style.setProperty("--remote-menu-available-height", `max(0px, calc(${Math.max(0, bottom - top - 12)}px - env(safe-area-inset-bottom)))`);
}

window.addEventListener("resize", syncRemoteMenuBounds);
window.addEventListener("scroll", syncRemoteMenuBounds, { passive: true });
window.visualViewport?.addEventListener("resize", syncRemoteMenuBounds);
window.visualViewport?.addEventListener("scroll", syncRemoteMenuBounds);
window.addEventListener("remote-invitation-changed", () => renderRemoteAccess(state.data?.remote_access));

function renderRemoteAccess(remoteAccess) {
  if (!remoteAccess) remoteAccess = nativeRemoteAccess;
  const internet = window.BilikaraRemoteTransport?.mode === "internet";
  if (!internet && document.documentElement.dataset.nativeHost === "true" && !remoteAccess) return;
  const invitation = internet ? window.BilikaraRemoteTransport.invitation?.() : null;
  // A public Remote snapshot has no LAN address. Never invent one from its origin.
  const candidates = [remoteAccess?.preferred_url, ...(remoteAccess?.lan_urls || []), remoteAccess?.local_url];
  const localUrl = candidates.find((value) => {
    try {
      const url = new URL(value);
      return /^https?:$/.test(url.protocol) && !["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
    } catch { return false; }
  }) || (!internet ? `${window.location.origin}/remote` : "");
  const signature = JSON.stringify({ language: state.language, localUrl, invitation });
  if (signature === state.remoteAccessRenderSignature) return;
  state.remoteAccessRenderSignature = signature;
  const card = elements.remoteQrContent;
  const local = document.getElementById("remote-share-local");
  const publicEntry = document.getElementById("remote-share-public");
  local.hidden = !localUrl;
  publicEntry.hidden = !internet;
  card.classList.toggle("is-dual", Boolean(localUrl && internet));
  if (elements.remotePopoverUrlLink) {
    elements.remotePopoverUrlLink.href = localUrl;
    elements.remotePopoverUrlLink.textContent = localUrl ? (new URL(localUrl).origin + new URL(localUrl).pathname) : "";
  }
  elements.remotePopoverUrlHint.textContent = t("internetRemote.localSameNetwork");
  renderRemoteQr(localUrl, [{ image: elements.remotePopoverQrImage, placeholder: elements.remotePopoverQrPlaceholder }]);
  const password = document.getElementById("remote-share-password");
  password.textContent = invitation?.password || "";
  password.parentElement.hidden = !invitation;
  renderRemoteQr(invitation?.url || "", [{
    image: document.getElementById("remote-public-qr-image"),
    placeholder: document.getElementById("remote-public-qr-placeholder"),
    emptyMessage: t("remote.shareUnavailable"),
  }]);
  syncRemoteMenuBounds();
}

function renderRemoteQr(url, targets = []) {
  const normalizedUrl = String(url || "").trim();
  for (const { image, placeholder, emptyMessage } of targets) {
    if (!image || !placeholder) continue;
    image.onload = null;
    image.onerror = null;
    image.classList.add("hidden");
    placeholder.classList.remove("hidden");
    if (!normalizedUrl) {
      image.removeAttribute("src");
      placeholder.textContent = emptyMessage || t("remote.noAddress");
      continue;
    }
    try {
      const code = window.qrcode(0, "M");
      // Invitations and normalized URLs are ASCII; Unicode URLs are percent encoded.
      code.addData(new URL(normalizedUrl).href, "Byte");
      code.make();
      const count = code.getModuleCount();
      let path = "";
      for (let row = 0; row < count; row += 1) {
        for (let col = 0; col < count; col += 1) {
          if (code.isDark(row, col)) path += `M${col},${row}h1v1h-1z`;
        }
      }
      // Access cards share the Host's outer white frame. Do not add a second
      // frame inside the SVG; preserve every encoded module at any URL length.
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${count} ${count}"><rect width="${count}" height="${count}" fill="white"/><path d="${path}" fill="black" /></svg>`;
      // Inline SVG works with the public Worker's strict img-src CSP (no
      // data: images). Only numeric modules from the local encoder enter SVG.
      const documentSvg = new DOMParser().parseFromString(svg, "image/svg+xml");
      const qr = document.importNode(documentSvg.documentElement, true);
      qr.setAttribute("width", "100%");
      qr.setAttribute("height", "100%");
      qr.setAttribute("aria-hidden", "true");
      image.removeAttribute("src");
      placeholder.replaceChildren(qr);
      syncRemoteMenuBounds();
    } catch {
      image.removeAttribute("src");
      placeholder.textContent = t("remote.qrFailed");
    }
  }
}

window.addEventListener("remote-connection-message", (event) => {
  // A failed first join is stated in the join form, next to its own retry.
  if (event.detail?.isError && event.detail.firstJoin) return setAppMessage("");
  setAppMessage(event.detail?.message, event.detail?.isError, event.detail?.recovering || Boolean(state.finishManualReconnect));
});

window.addEventListener("remote-connection-failed", () => {
  state.finishManualReconnect?.(false);
  setRemoteConnectionPhase("offline");
});
window.addEventListener("remote-connection-ready", () => {
  closeRescanForRecovery();
  state.finishManualReconnect?.(true);
  state.remoteReconnectNeedsSnapshot = false;
  clearRemoteIssue("remote-connection-offline");
  setRemoteConnectionPhase("connected");
});

async function reconnectRemote() {
  if (state.finishManualReconnect) return;
  const transport = window.BilikaraRemoteTransport;
  let timer;
  const completion = new Promise(resolve => {
    state.finishManualReconnect = resolve;
    timer = window.setTimeout(() => resolve(false), 20_000);
  });
  state.remoteReconnectNeedsSnapshot = true;
  renderRemoteConnectionStatus();
  let connected = false;
  try {
    if (transport?.mode === "internet") {
      if (!transport.reconnectNow?.()) state.finishManualReconnect(false);
    } else {
      clearEventStreamReconnectTimer();
      state.eventStreamRetryMs = eventStreamInitialRetryMs;
      connectStateStream(); // Replaces the old EventSource before opening the new one.
    }
    connected = await completion;
  } finally {
    window.clearTimeout(timer);
    state.finishManualReconnect = null;
    if (!connected) {
      setRemoteConnectionPhase("offline");
      if (!state.toastOffersReconnect || !elements.appToast.classList.contains("is-error")) {
        setAppMessage(t("remote.connectionOfflineToast"), true, true);
      }
    }
    renderRemoteConnectionStatus();
  }
}

window.addEventListener("remote-operation-message", (event) => {
  setAppMessage(event.detail?.message, event.detail?.isError);
});

function setFormMessage(message, isError = false) {
  setAppMessage(message, isError);
}

// A request that never reached the Host carries only the browser's own
// English words, which differ between engines.
function browserFailureMessage(message) {
  const raw = String(message || "");
  if (/\baborted\b|^The request timed out\.?$/i.test(raw)) return t("error.requestTimeout");
  return /^(?:Failed to fetch|Load failed|NetworkError|The network connection was lost|The Internet connection appears|Could not connect to the server)/i.test(raw)
    ? t("remote.connectionOfflineToast") : message;
}

function setAppMessage(message, isError = false, offerReconnect = false) {
  if (state.lanDisplaySuspended && (offerReconnect || (!message && state.toastOffersReconnect))) return;
  if (isError) message = browserFailureMessage(message);
  if (state.lanRecoveryFailed && message === t("remote.connectionOfflineToast")) message = t("remote.resumeLanFailed");
  if (String(message).includes("下载需要登录 Bilibili")) message = localizedCacheMessage(message);
  if (!elements.appToast) {
    return;
  }
  if (state.appToastTimer) {
    window.clearTimeout(state.appToastTimer);
    state.appToastTimer = null;
  }
  const toastParent = document.querySelector("dialog[open]") || document.body;
  if (elements.appToast.parentElement !== toastParent) toastParent.append(elements.appToast);
  elements.appToast.classList.toggle("is-request", false);
  (elements.toastMessage || elements.appToast).textContent = message || "";
  const transport = window.BilikaraRemoteTransport;
  state.toastOffersReconnect = Boolean(offerReconnect && (transport?.mode !== "internet" || transport.reconnectNow));
  state.remoteOfflineToast = state.toastOffersReconnect && message === t("remote.connectionOfflineToast");
  if (elements.issueReconnect) elements.issueReconnect.hidden = !state.toastOffersReconnect;
  const rescan = document.getElementById("remote-issue-rescan");
  if (rescan) rescan.hidden = !(state.lanRecoveryFailed && state.toastOffersReconnect);
  elements.appToast.classList.toggle("has-reconnect-action", state.toastOffersReconnect);
  elements.appToast.classList.toggle("is-error", Boolean(isError));
  elements.appToast.classList.toggle("hidden", !message);
  if (message && !state.toastOffersReconnect) {
    state.appToastTimer = window.setTimeout(() => {
      elements.appToast.classList.add("hidden");
      state.appToastTimer = null;
      if (remoteIssueSignatureSet().has("remote-connection-offline")) {
        setAppMessage(t("remote.connectionOfflineToast"), true, true);
      }
    }, globalThis.BilikaraPartSelector?.toastTime?.(message, isError) || (isError ? 5200 : 3200));
  }
}

function setSearchMessage(message, isError = false) {
  if (elements.searchMessage) elements.searchMessage.textContent = "";
  if (isError && message) setAppMessage(message, true);
}

function setSharedSearchMessage(message, isError = false) {
  if (elements.sharedSearchMessage) elements.sharedSearchMessage.textContent = "";
  if (isError && message) setAppMessage(message, true);
}

function setMessageForSource(source, message, isError = false) {
  if (source === "search" || source === "local") {
    setSearchMessage(message, isError);
    return;
  }
  if (source === "shared") {
    setSharedSearchMessage(message, isError);
    return;
  }
  if (source === "favorites") {
    setFavlistBrowseMessage(message, isError);
    return;
  }
  if (source === "uids") {
    setSourcesFollowBrowseMessage(message, isError);
    return;
  }
  if (["categories", "name", "artist"].includes(source)) {
    const panel = source === "categories"
      ? elements.remoteDiscoverCategoriesPanel
      : source === "artist"
        ? elements.remoteDiscoverArtistPanel
        : elements.remoteDiscoverNamePanel;
    const messageElement = panel?.querySelector(".tag-browser-message");
    if (messageElement) {
      messageElement.textContent = message || "";
      messageElement.classList.toggle("is-error", Boolean(isError));
      return;
    }
  }
  if (source === "gatcha") {
    setGatchaMessage(message, isError);
    return;
  }
  setFormMessage(message, isError);
}

function localizedCacheMessage(message, cacheStatus = "") {
  return globalThis.BilikaraPartSelector?.cacheMessage(message, cacheStatus) ?? String(message || "").trim();
}

function duplicateConfirmMessage(duplicateItem, sessionEntry, activeItem) {
  const title = duplicateItem?.display_title || activeItem?.display_title || sessionEntry?.display_title || t("request.thisSong");
  const count = Number(sessionEntry?.request_count || 0);
  if (activeItem && count > 0) {
    return t("request.duplicateActiveAndSession", { title, count });
  }
  if (activeItem) {
    return t("request.duplicateActive", { title });
  }
  return t("request.duplicateSession", { title, count: count || 1 });
}

async function apiPost(url, payload = {}, options = {}) {
  if (["/api/playlist/remove", "/api/playlist/move-next", "/api/playlist/play-now",
    "/api/playlist/resort", "/api/playlist/clear", "/api/player/next"].includes(url)
    && payload.expected_queue_version === undefined && state.data?.queue_mutation_version >= 1 && state.data?.queue_version) {
    payload = { ...payload, expected_queue_version: state.data.queue_version };
  }
  const timeoutMs = Math.max(0, Number(options.timeoutMs || 0));
  const returnEnvelope = options.returnEnvelope === true;
  const controller = timeoutMs > 0 && typeof AbortController === "function"
    ? new AbortController()
    : null;
  const timeoutId = controller
    ? window.setTimeout(() => controller.abort(), timeoutMs)
    : null;
  try {
    const response = await fetch(url, {
      method: "POST",
      credentials: "same-origin",
      headers: clientHeaders({ "Content-Type": "application/json" }),
      body: JSON.stringify(payload),
      ...(controller ? { signal: controller.signal } : {}),
    });
    const data = await response.json();
    if (!response.ok || !data.ok) {
      if (data.code === "queue_changed" && data.data) applyStateSnapshot(data.data);
      const error = new Error(localizedApiMessage(data.error) || t("error.requestFailed"));
      error.status = response.status;
      error.code = data.code || "";
      error.payload = data;
      throw error;
    }
    return returnEnvelope ? data : data.data;
  } catch (error) {
    if (error?.name === "AbortError") {
      throw new Error(t("error.requestTimeout"));
    }
    throw error;
  } finally {
    if (timeoutId !== null) {
      window.clearTimeout(timeoutId);
    }
  }
}

async function apiPostExactStateCommand(url, payload = {}, options = {}) {
  const envelope = await apiPost(url, payload, {
    ...options,
    returnEnvelope: true,
  });
  return {
    snapshotAccepted: applyStateSnapshot(envelope.data),
    commandApplied: envelope.stale !== true,
  };
}

function normalizedRemoteIdentity(payload) {
  return {
    registered: Boolean(payload?.registered),
    name: String(payload?.name || "").trim(),
    userId: String(payload?.user_id || ""),
    sessionId: String(payload?.session_id || "").trim(),
  };
}

let pastNamesRequest = null;
let pastNamesSelect = null;

function syncPastNames(snapshot) {
  const version = snapshot?.capabilities?.past_names;
  const key = version && JSON.stringify([snapshot.state_epoch, version]);
  if (key && key === pastNamesRequest?.key) return;
  if (pastNamesSelect) pastNamesSelect.remove();
  pastNamesSelect = null;
  pastNamesRequest = null;
  if (!key) return;
  const request = {key};
  pastNamesRequest = request;
  void fetch("/api/remote/past-names", {cache: "no-store", headers: clientHeaders()})
    .then(async response => {
      const payload = await response.json();
      if (request !== pastNamesRequest) return;
      if (!response.ok || !payload.ok) throw Error();
      if (!Array.isArray(payload.data) || !payload.data.length) {
        pastNamesRequest = null;
        return;
      }
      const select = document.createElement("select");
      select.id = "remote-past-names";
      select.className = "remote-past-names";
      select.dataset.i18nAriaLabel = "userSync.pastNames";
      select.setAttribute("aria-label", t("userSync.pastNames"));
      const placeholder = new Option(t("userSync.pastNames"), "");
      placeholder.dataset.i18n = "userSync.pastNames";
      select.add(placeholder);
      for (const row of payload.data) select.add(new Option(row.name, row.requester));
      select.onchange = event => {
        const name = select.value;
        select.selectedIndex = 0;
        if (name) void submitRemoteIdentity(event, name);
      };
      pastNamesSelect = select;
      renderRemoteIdentity();
    }).catch(() => {
      if (request === pastNamesRequest) pastNamesRequest = null;
    });
}

function renderRemoteIdentity() {
  const identity = state.remoteIdentity;
  const registered = Boolean(identity.registered && identity.name);
  const renameMode = registered && state.remoteIdentityModalMode === "rename";
  const modalOpen = (!registered && (window.BilikaraRemoteTransport?.mode !== "internet" || state.data?.session_user_edit_version >= 1)) || renameMode;

  // Safari drops a press when its button is rewritten before the release.
  const write = (element, text) => { if (element && element.textContent !== text) element.textContent = text; };
  write(elements.remoteIdentityName, registered ? identity.name : "—");
  if (elements.remoteIdentityRename) {
    const unavailable = window.BilikaraRemoteTransport?.mode === "internet" && !(state.data?.session_user_edit_version >= 1);
    elements.remoteIdentityRename.disabled = !registered || state.remoteIdentitySaving || unavailable;
    elements.remoteIdentityRename.title = unavailable ? t("remoteIdentity.upgradeRequired") : t("remoteIdentity.rename");
  }
  if (elements.remoteIdentityAway) {
    const internetMode = window.BilikaraRemoteTransport?.mode === "internet";
    const entries = Array.isArray(state.data?.session_user_entries) ? state.data.session_user_entries : [];
    const ownEntry = entries.find((entry) => entry.id === identity.userId)
      || entries.find((entry) => entry.name === identity.name);
    const isAway = Boolean(ownEntry?.away);
    elements.remoteIdentityAway.hidden = internetMode;
    elements.remoteIdentityAway.disabled = !registered || state.remoteIdentitySaving || internetMode;
    elements.remoteIdentityAway.setAttribute("aria-pressed", String(isAway));
    if (state.remoteIdentitySaving) elements.remoteIdentityAway.setAttribute("aria-busy", "true");
    else elements.remoteIdentityAway.removeAttribute("aria-busy");
    const awayLabel = t(state.remoteIdentitySaving ? "remoteIdentity.saving" : isAway ? "remoteIdentity.back" : "remoteIdentity.away");
    if (elements.remoteIdentityAway.textContent !== awayLabel) {
      elements.remoteIdentityAway.textContent = awayLabel;
    }
    elements.remoteIdentityAway.classList.toggle("is-away", isAway);
  }
  if (pastNamesSelect) {
    const anchor = modalOpen ? elements.remoteIdentityInput : document.getElementById("remote-requester-row");
    if (anchor && anchor.nextElementSibling !== pastNamesSelect) anchor.after(pastNamesSelect);
    pastNamesSelect.disabled = state.remoteIdentityChecking || state.remoteIdentitySaving;
    if (state.remoteIdentitySaving) pastNamesSelect.setAttribute("aria-busy", "true");
    else pastNamesSelect.removeAttribute("aria-busy");
  }
  const identityModal = elements.remoteIdentityModal;
  const identityWasOpen = Boolean(identityModal && !identityModal.classList.contains("hidden")
    && !identityModal.classList.contains("closing"));
  if (identityModal && modalOpen) {
    identityModal.classList.remove("hidden", "closing");
    identityModal.inert = false;
    if (!identityWasOpen) remoteModalOpened("identity");
  } else if (identityModal && !identityModal.classList.contains("hidden") && !identityModal.classList.contains("closing")) {
    const finish = () => {
      if (!identityModal.classList.contains("closing")) return;
      identityModal.classList.add("hidden");
      identityModal.classList.remove("closing");
      syncRemoteShellInert();
      remoteModalClosed("identity");
    };
    identityModal.inert = true;
    identityModal.classList.add("closing");
    const animation = prefersReducedMotion() ? null : identityModal.querySelector(".remote-identity-card")?.getAnimations()
      .find((entry) => entry.animationName === "scale-to-center-card");
    if (animation) animation.finished.then(finish, finish);
    else finish();
  }
  document.body.classList.toggle("remote-identity-modal-open", modalOpen);
  if (modalOpen) {
    retireTransientPlaybackModalForModal();
  }
  syncRemoteShellInert();
  write(elements.remoteIdentityTitle, t(renameMode ? "remoteIdentity.renameTitle" : "remoteIdentity.registerTitle"));
  write(elements.remoteIdentityDescription, t(renameMode ? "remoteIdentity.renameDescription" : "remoteIdentity.registerDescription"));
  // A new device cannot skip its name; renaming can be left.
  for (const button of [elements.remoteIdentityCancel, elements.remoteIdentityClose]) button?.classList.toggle("hidden", !renameMode);
  // The registration modal covers the header exit inside Android Remote mode.
  document.getElementById("remote-identity-mode-exit")
    ?.classList.toggle("hidden", renameMode || !state.remoteModeExitAvailable);
  if (elements.remoteIdentitySubmit) {
    write(elements.remoteIdentitySubmit, t(
      state.remoteIdentitySaving
        ? "remoteIdentity.saving"
        : renameMode
          ? "remoteIdentity.renameSubmit"
          : "remoteIdentity.registerSubmit",
    ));
    elements.remoteIdentitySubmit.disabled = state.remoteIdentityChecking || state.remoteIdentitySaving;
    if (state.remoteIdentitySaving) elements.remoteIdentitySubmit.setAttribute("aria-busy", "true");
    else elements.remoteIdentitySubmit.removeAttribute("aria-busy");
  }
  if (elements.remoteIdentityInput) {
    elements.remoteIdentityInput.disabled = state.remoteIdentityChecking || state.remoteIdentitySaving;
  }
  if (state.remoteIdentityError && state.remoteIdentityError !== state.remoteIdentityLastToast) {
    setAppMessage(state.remoteIdentityError, true);
  }
  state.remoteIdentityLastToast = state.remoteIdentityError;

}

function applyRemoteIdentity(payload) {
  const wasRegistered = Boolean(state.remoteIdentity?.registered);
  state.remoteIdentity = normalizedRemoteIdentity(payload);
  globalThis.BilikaraLocalVideos?.sync(state.data);
  state.remoteIdentityChecking = false;
  state.remoteIdentitySaving = false;
  state.remoteIdentityModalMode = "register";
  state.remoteIdentityError = "";
  renderRemoteIdentity();
  if (!wasRegistered && state.remoteIdentity.registered && state.eventStreamHealthy) {
    reportNativeRemoteConnection("connected");
  }
}

async function fetchRemoteIdentity({ showExpired = false } = {}) {
  state.remoteIdentityChecking = true;
  state.remoteIdentityError = "";
  renderRemoteIdentity();
  const controller = window.BilikaraRemoteTransport?.mode === "internet" ? null : new AbortController();
  const deadline = controller && window.setTimeout(() => controller.abort(), 4000);
  try {
    const response = await fetch("/api/remote-identity", {
      cache: "no-store",
      credentials: "same-origin",
      signal: controller?.signal,
      headers: clientHeaders(),
    });
    const payload = await response.json();
    if (reenterExpiredLocalRemote(response, payload)) return;
    if (!response.ok || !payload.ok) {
      throw new Error(localizedApiMessage(payload.error) || t("error.requestFailed"));
    }
    applyRemoteIdentity(payload.data);
    state.retryIdentityOnConnect = false;
    if (showExpired && !state.remoteIdentity.registered) {
      state.remoteIdentityError = t("remoteIdentity.expired");
      renderRemoteIdentity();
    }
  } catch (error) {
    state.retryIdentityOnConnect = true;
    state.remoteIdentityChecking = false;
    state.remoteIdentityError = error?.message || t("error.requestFailed");
    renderRemoteIdentity();
  } finally {
    if (controller) window.clearTimeout(deadline);
  }
}

function syncRemoteIdentityWithSnapshot(snapshot) {
  syncPastNames(snapshot);
  if (!state.remoteIdentity.registered) {
    renderRemoteIdentity();
    return;
  }
  if (state.remoteIdentitySaving || state.remoteIdentityChecking) {
    return;
  }
  const sessionId = String(snapshot?.remote_session_id || "").trim();
  const users = Array.isArray(snapshot?.session_users) ? snapshot.session_users : [];
  const identityIsCurrent = sessionId
    && sessionId === state.remoteIdentity.sessionId
    && users.includes(state.remoteIdentity.name);
  if (identityIsCurrent) {
    return;
  }
  // Re-check only when SSE reveals a session/name mismatch. This keeps other
  // tabs in sync after rename without adding a polling loop.
  void fetchRemoteIdentity({ showExpired: true });
}

function openRemoteIdentityRename() {
  if (!state.remoteIdentity.registered || state.remoteIdentitySaving) {
    return;
  }
  state.remoteIdentityRenameTarget = { ...state.remoteIdentity };
  state.remoteIdentityModalMode = "rename";
  state.remoteIdentityError = "";
  if (elements.remoteIdentityInput) {
    elements.remoteIdentityInput.value = state.remoteIdentity.name;
  }
  renderRemoteIdentity();
  elements.remoteIdentityInput?.focus({ preventScroll: true });
  elements.remoteIdentityInput?.select();
}

function closeRemoteIdentityRename() {
  if (!state.remoteIdentity.registered || state.remoteIdentitySaving || state.remoteIdentityModalMode !== "rename") {
    return;
  }
  state.remoteIdentityModalMode = "register";
  state.remoteIdentityError = "";
  renderRemoteIdentity();
  const modal = elements.remoteIdentityModal;
  const animations = modal?.querySelector(".remote-identity-card")?.getAnimations() || [];
  Promise.allSettled(animations.map((animation) => animation.finished)).then(() => {
    if (modal?.classList.contains("hidden") && state.remoteIdentity.registered
      && state.remoteIdentityModalMode !== "rename" && !anotherRemoteModalIsOpen()
      && (document.activeElement === document.body || modal.contains(document.activeElement))) {
      elements.remoteIdentityRename?.focus({ preventScroll: true });
    }
  });
}

async function submitRemoteIdentity(event, pastRequester = "") {
  event.preventDefault();
  if (state.remoteIdentityChecking || state.remoteIdentitySaving) {
    return;
  }
  const name = String(pastRequester || elements.remoteIdentityInput?.value || "").trim();
  if (!name || Array.from(name).length > 24) {
    state.remoteIdentityError = t(name ? "session.nameLength" : "remoteIdentity.required");
    state.remoteIdentityLastToast = "";
    renderRemoteIdentity();
    return;
  }
  const renameMode = !pastRequester && state.remoteIdentity.registered && state.remoteIdentityModalMode === "rename";
  state.remoteIdentitySaving = true;
  state.remoteIdentityError = "";
  renderRemoteIdentity();
  try {
    const identity = await apiPost(
      renameMode ? "/api/remote-identity/rename" : "/api/remote-identity/register",
      renameMode ? { name, user_id: state.remoteIdentityRenameTarget?.userId || state.remoteIdentity.userId,
        expected_name: state.remoteIdentityRenameTarget?.name || state.remoteIdentity.name } : { name },
    );
    applyRemoteIdentity(identity);
    if (elements.remoteIdentityInput) {
      elements.remoteIdentityInput.value = "";
    }
  } catch (error) {
    if (error.code === "session_user_already_exists") {
      if (await confirmRemoteAction({
        title: "remoteIdentity.claimTitle",
        message: t("remoteIdentity.confirmClaim", { name }),
        action: "remoteIdentity.claimAction",
      })) {
        try {
          state.remoteIdentitySaving = true;
          renderRemoteIdentity();
          const identity = await apiPost("/api/remote-identity/register", { name, claim: true });
          applyRemoteIdentity(identity);
          if (elements.remoteIdentityInput) {
            elements.remoteIdentityInput.value = "";
          }
          return;
        } catch (innerError) {
          state.remoteIdentitySaving = false;
          state.remoteIdentityError = innerError?.message || t("error.requestFailed");
          renderRemoteIdentity();
          return;
        }
      }
    }
    state.remoteIdentitySaving = false;
    state.remoteIdentityError = error?.message || t("error.requestFailed");
    renderRemoteIdentity();
  } finally {
    if (!state.remoteIdentitySaving) syncRemoteIdentityWithSnapshot(state.data);
  }
}

function ratingLog(message) {
  console.log("[rating]", message);
  try {
    fetch("/api/rating/log", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ message }),
      keepalive: true,
    }).catch(() => {});
  } catch (e) { /* ignore */ }
}

function submitSongRating(item, score, trigger = null) {
  const bvid = String(item?.bvid || "").trim();
  const playId = ratingSubmissionPlayId(item);
  const sessionUserName = ratingSubmissionUserName(item);
  const sessionUserId = ratingSubmissionUserId(item);
  if (!bvid) {
    return null;
  }
  const submissionKey = ratingSubmissionKey({ ...item, play_id: playId, requester_name: sessionUserName });
  if (submissionKey && (hasSubmittedSongRating(item) || serverRatingStatus(item) === "sending" || state.ratingPendingKeys.has(submissionKey))) {
    ratingLog("submit BLOCKED by dedup: playId=" + playId + " score=" + score);
    return false;
  }
  if (submissionKey) {
    state.ratingPendingKeys.add(submissionKey);
    // The user submitted a manual rating — cancel any pending auto-rating
    // for this item so the auto score=5 doesn't override the user's choice.
    state.pendingAutoRatings.delete(playId);
    // Also remove it from the flush queue if it's already been moved there.
    state.autoRatingFlushQueue = state.autoRatingFlushQueue.filter(
      (entry) => entry.playId !== playId
    );
  }
  ratingLog("submit OK: playId=" + playId + " score=" + score + " user=" + sessionUserName);
  const payload = {
    session_user_name: sessionUserName,
    play_id: playId,
    bvid,
    score: Math.max(1, Math.min(5, Math.trunc(Number(score) || 5))),
  };
  const button = trigger && "disabled" in trigger ? trigger : null;
  const wasDisabled = button?.disabled;
  if (button) {
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
  }
  renderCurrentRatingButton(state.data?.current_item);
  fetch("/api/rating/submit", {
    method: "POST",
    headers: clientHeaders({ "Content-Type": "application/json" }),
    body: JSON.stringify(payload),
    keepalive: true,
  }).then(async (response) => {
    const result = await response.json();
    if (!response.ok || result?.ok !== true || result?.success === false || result?.data?.success !== true) {
      throw new Error(localizedApiMessage(result?.error) || t("error.requestFailed"));
    }
    if (submissionKey) {
      if (result?.data?.queued) state.ratingQueuedKeys.add(submissionKey);
      else state.ratingSubmittedKeys.add(submissionKey);
      if (!result?.data?.duplicate) {
        state.ratingSavedScores.set(submissionKey, payload.score);
        const entry = (state.data?.song_ratings || []).find(entry => (
          entry.play_id === playId
          && (entry.session_user_id ? entry.session_user_id === sessionUserId : entry.session_user_name === sessionUserName)
        ));
        if (entry) entry.score = payload.score;
      }
    }
  }).catch((error) => {
    if (submissionKey) {
      state.ratingSubmittedKeys.delete(submissionKey);
    }
    console.warn("Rating submit failed:", error);
    setAppMessage(error.message || t("error.requestFailed"), true);
  }).finally(() => {
    state.ratingPendingKeys.delete(submissionKey);
    renderCurrentRatingButton(state.data?.current_item);
    if (button) {
      button.disabled = wasDisabled;
      button.removeAttribute("aria-busy");
    }
  });
  return true;
}

function ratingItemUrl(item) {
  return String(item?.resolved_url || item?.original_url || item?.url || "").trim();
}

function safeHttpUrl(value) {
  const raw = String(value || "").trim();
  if (!raw) {
    return "";
  }
  try {
    const url = new URL(raw, window.location.href);
    return url.protocol === "http:" || url.protocol === "https:" ? url.href : "";
  } catch {
    return "";
  }
}

function normalizedPlaybackCoverUrl(item) {
  if (window.BilikaraLocalVideoPlayback?.isLocal(item)) return window.BilikaraLocalVideos?.current?.coverUrl(item.local_video?.cover) || "";
  const rawCoverUrl = String(item?.cover_url || "").trim();
  const normalizedCoverUrl = window.BilikaraSongDetail?.normalizeBilibiliImageUrl?.(rawCoverUrl)
    || rawCoverUrl;
  return safeHttpUrl(normalizedCoverUrl);
}

function syncPlaybackCoverImage(image, coverUrl, identity) {
  if (!image) {
    return;
  }
  const normalizedUrl = String(coverUrl || "");
  const normalizedIdentity = String(identity || "");
  const previousIdentity = String(image.dataset.coverIdentity || "");
  image.dataset.coverIdentity = normalizedIdentity;

  if (!normalizedUrl) {
    const nextSequence = Number(image.dataset.coverSequence || 0) + 1;
    image.dataset.coverSequence = String(nextSequence);
    delete image.dataset.coverUrl;
    image.onload = null;
    image.onerror = null;
    image.removeAttribute("src");
    image.classList.add("hidden");
    return;
  }

  const sameUrl = image.dataset.coverUrl === normalizedUrl;
  if (sameUrl && previousIdentity === normalizedIdentity) {
    return;
  }

  const sequence = Number(image.dataset.coverSequence || 0) + 1;
  image.dataset.coverSequence = String(sequence);
  image.dataset.coverUrl = normalizedUrl;
  image.onload = () => {
    if (
      image.dataset.coverSequence !== String(sequence)
      || image.dataset.coverUrl !== normalizedUrl
      || image.dataset.coverIdentity !== normalizedIdentity
    ) {
      return;
    }
    image.classList.remove("hidden");
  };
  image.onerror = () => {
    if (
      image.dataset.coverSequence !== String(sequence)
      || image.dataset.coverUrl !== normalizedUrl
      || image.dataset.coverIdentity !== normalizedIdentity
    ) {
      return;
    }
    image.classList.add("hidden");
  };
  if (sameUrl) {
    image.classList.toggle("hidden", !(image.complete && image.naturalWidth > 0));
    return;
  }
  image.classList.add("hidden");
  image.src = normalizedUrl;
}

function setPlaybackDockMarqueeText(container, textNode, value) {
  if (!container || !textNode) {
    return;
  }
  const text = String(value || "");
  if (textNode.textContent === text) return;
  globalThis.BilikaraTextMarquee?.reset(container, textNode);
  if (textNode.textContent !== text) {
    textNode.textContent = text;
  }
  container.classList.remove("is-scrolling");
  container.dataset.textOverflow = "false";
  container.style.removeProperty("--playback-dock-marquee-offset");
  container.style.removeProperty("--playback-dock-marquee-duration");
}

function syncPlaybackDockMarquees() {
  const evidence = {};
  for (const [key, container, textNode] of [
    ["title", elements.playbackDockTitle, elements.playbackDockTitleText],
    ["requester", elements.playbackDockRequester, elements.playbackDockRequesterText],
  ]) {
    if (!container || !textNode) {
      continue;
    }
    container.classList.remove("is-scrolling");
    const availableWidth = container.clientWidth;
    const naturalWidth = textNode.scrollWidth;
    const distance = Math.max(0, naturalWidth - availableWidth);
    const overflowing = distance > 1;
    container.dataset.textOverflow = String(overflowing);
    if (overflowing) {
      const durationSeconds = Math.max(6, Math.min(16, 3 + (distance / 28)));
      container.style.setProperty("--playback-dock-marquee-offset", `${-distance}px`);
      container.style.setProperty("--playback-dock-marquee-duration", `${durationSeconds}s`);
      container.classList.add("is-scrolling");
      globalThis.BilikaraTextMarquee?.configure(container, textNode, availableWidth, naturalWidth);
      if (key === "requester") {
        renderListRequester(container.querySelector(":scope > .text-marquee-copy"), state.data?.current_item?.requester_name, state.data?.current_item?.requester_user_id);
      }
    } else {
      globalThis.BilikaraTextMarquee?.reset(container, textNode);
      container.style.removeProperty("--playback-dock-marquee-offset");
      container.style.removeProperty("--playback-dock-marquee-duration");
    }
    evidence[key] = { availableWidth, naturalWidth, distance, overflowing };
  }
  state.playbackDockMarqueeEvidence = evidence;
}

function schedulePlaybackDockMarquee() {
  if (state.playbackDockMarqueeFrame !== null) {
    return;
  }
  state.playbackDockMarqueeFrame = window.requestAnimationFrame(() => {
    state.playbackDockMarqueeFrame = null;
    if (!elements.playbackDock?.classList.contains("hidden")) {
      syncPlaybackDockMarquees();
    }
  });
}

function resetPlaybackDockMarquees() {
  if (state.playbackDockMarqueeFrame !== null) {
    window.cancelAnimationFrame(state.playbackDockMarqueeFrame);
    state.playbackDockMarqueeFrame = null;
  }
  setPlaybackDockMarqueeText(elements.playbackDockTitle, elements.playbackDockTitleText, "");
  setPlaybackDockMarqueeText(elements.playbackDockRequester, elements.playbackDockRequesterText, "");
  state.playbackDockMarqueeEvidence = null;
}

function ratingOwnerUid(item) {
  const rawMid = item?.owner_mid ?? item?.mid;
  const uid = String(rawMid || "").trim();
  return /^\d+$/.test(uid) ? uid : "";
}

function ratingSubmissionUserName(item) {
  return selectedRequesterName()
    || String(item?.requester_name || "").trim()
    || String(state.data?.current_item?.requester_name || "").trim()
    || String(state.data?.session_users?.[0] || "").trim()
    || "unknown";
}

function ratingSubmissionPlayId(item) {
  const bvid = String(item?.bvid || "").trim();
  return String(item?.play_id || item?.id || item?.item_id || state.ratingPromptItemId || bvid).trim();
}

function ratingSubmissionUserId(item) {
  return state.data?.session_user_entries?.find(user => user.name === ratingSubmissionUserName(item))?.id || "";
}

function ratingBelongsToUser(entry, item) {
  const id = ratingSubmissionUserId(item);
  return id && entry.session_user_id ? entry.session_user_id === id
    : String(entry.session_user_name || "").toLowerCase() === ratingSubmissionUserName(item).toLowerCase();
}

function ratingSubmissionKey(item) {
  const playId = ratingSubmissionPlayId(item);
  if (!playId) {
    return "";
  }
  return `${state.data?.session_generation ?? state.remoteIdentity?.session_id ?? ""}::${ratingSubmissionUserId(item) || ratingSubmissionUserName(item).toLowerCase()}::${playId}`;
}

function serverRatingStatus(item) {
  const playId = ratingSubmissionPlayId(item);
  const entry = (state.data?.song_ratings || []).find(entry => entry.play_id === playId
    && ratingBelongsToUser(entry, item));
  const key = ratingSubmissionKey(item);
  if (entry && !["waiting", "sending"].includes(entry.status)) state.ratingQueuedKeys.delete(key);
  if (entry) return entry.status;
  if (playId !== ratingSubmissionPlayId(state.data?.current_item)) state.ratingQueuedKeys.delete(key);
  return state.ratingQueuedKeys.has(key) ? "waiting" : "";
}

function isSongRatingQueued(item) {
  return ["waiting", "sending"].includes(serverRatingStatus(item));
}

function hasSubmittedSongRating(item) {
  const key = ratingSubmissionKey(item);
  return serverRatingStatus(item) === "accepted" || Boolean(key && state.ratingSubmittedKeys.has(key));
}

function savedSongRatingScore(item) {
  if (!item) return 5;
  const entry = (state.data?.song_ratings || []).find(entry => (
    entry.play_id === ratingSubmissionPlayId(item)
    && ratingBelongsToUser(entry, item)
  ));
  const score = Number(entry?.score ?? state.ratingSavedScores.get(ratingSubmissionKey(item)) ?? 5);
  return Math.max(1, Math.min(5, Math.trunc(score) || 5));
}

function normalizeRatingPromptItem(item) {
  if (!item) {
    return null;
  }
  const id = String(item.id || item.item_id || item.play_id || item.bvid || "").trim();
  return {
    ...item,
    id,
    play_id: String(item.play_id || item.item_id || id).trim(),
    bvid: String(item.bvid || "").trim(),
    cover_url: String(item.cover_url || "").trim(),
  };
}

function previousRatingPromptItem(currentItem) {
  const currentId = String(currentItem?.id || "").trim();
  const playedItems = Array.isArray(state.data?.session_played) ? state.data.session_played : [];
  for (let index = playedItems.length - 1; index >= 0; index -= 1) {
    const entry = playedItems[index];
    const entryId = String(entry?.item_id || entry?.id || "").trim();
    if (entryId && entryId !== currentId) {
      const candidate = normalizeRatingPromptItem({ ...entry, id: entryId, play_id: entryId });
      return candidate?.bvid ? candidate : null;
    }
  }
  return null;
}

function ratingPromptItemsForItem(item) {
  return {
    previous: previousRatingPromptItem(item),
    current: normalizeRatingPromptItem(item),
  };
}

// Only Bilibili videos take a rating. With another current song the dialog begins
// at the previous one, and with neither of the two there is nothing to open.
function firstRatingTab(items) {
  return items.current && (items.current.bvid || !items.previous) ? "current" : "previous";
}

function nothingToRate(current) {
  const items = ratingPromptItemsForItem(current);
  return Boolean(items.current || state.data?.session_played?.length) && !items.current?.bvid && !items.previous;
}

function isItemRateable(item, isCurrent = false) {
  if (!item?.bvid || !selectedRequesterName() || state.data?.capabilities?.song_rating === false) return false;
  const playId = ratingSubmissionPlayId(item);
  const played = (state.data?.session_played || []).find(entry => String(entry.item_id || entry.id || "") === playId);
  // Current-song confirmation may be held by the Host until its accepted
  // playback observation reaches 50%; a skipped, ineligible song cannot be rated.
  return (Boolean(state.data?.current_item && playId === ratingSubmissionPlayId(state.data.current_item)) || Boolean(played?.threshold_reached))
    && !hasSubmittedSongRating(item)
    && serverRatingStatus(item) !== "sending"
    && !state.ratingPendingKeys.has(ratingSubmissionKey(item));
}

function refreshOpenRatingPrompt(current) {
  if (!state.ratingPromptElement) return;
  const items = ratingPromptItemsForItem(current);
  const selectedItem = activeRatingPromptItem();
  const selectedId = selectedItem ? ratingSubmissionPlayId(selectedItem) : "";
  const tab = ["current", "previous"].find(key => items[key]
    && ratingSubmissionPlayId(items[key]) === selectedId)
    || firstRatingTab(items);
  const changed = (items[tab] ? ratingSubmissionPlayId(items[tab]) : "") !== selectedId;
  state.ratingPromptItems = items;
  state.ratingPromptActiveTab = tab;
  state.ratingPromptItem = items[tab];
  state.ratingPromptItemId = String(items[tab]?.id || "");
  const submissionKey = items[tab] ? ratingSubmissionKey(items[tab]) : "";
  if (changed || submissionKey !== state.ratingPromptSubmissionKey) state.ratingPromptScoreDirty = false;
  state.ratingPromptSubmissionKey = submissionKey;
  if (!state.ratingPromptScoreDirty) state.ratingPromptScore = savedSongRatingScore(items[tab]);
  if (changed) renderRatingPromptContent();
  else syncRatingPromptControls();
}

function activeRatingPromptItem() {
  return normalizeRatingPromptItem(
    state.ratingPromptItems?.[state.ratingPromptActiveTab]
      || state.ratingPromptItems?.current
      || state.ratingPromptItem,
  );
}

function renderRatingStars(selected = state.ratingPromptScore) {
  const root = state.ratingPromptElement;
  if (!root) {
    return;
  }
  root.querySelectorAll("[data-rating-score]").forEach((button) => {
    const score = Number(button.dataset.ratingScore || "0");
    button.classList.toggle("active", score <= selected);
    button.setAttribute("aria-pressed", score === selected ? "true" : "false");
  });
}

// Says why the stars are off; a read-only dialog used to leave that to the reader.
function ratingUnavailableText(item) {
  if (!item || isItemRateable(item) || state.data?.capabilities?.song_rating === false
    || state.ratingPendingKeys.has(ratingSubmissionKey(item)) || serverRatingStatus(item) === "sending") return "";
  if (!item.bvid) return t("rating.bilibiliOnly");
  if (hasSubmittedSongRating(item)) return t("rating.ratedTitle");
  return selectedRequesterName() ? t("rating.notHeard") : "";
}

function syncRatingPromptControls() {
  const root = state.ratingPromptElement;
  if (!root) return;
  const item = activeRatingPromptItem();
  const rateable = isItemRateable(item);
  root.querySelectorAll("[data-rating-tab]").forEach(button => {
    button.disabled = !state.ratingPromptItems?.[button.dataset.ratingTab]?.bvid;
    button.classList.toggle("active", button.dataset.ratingTab === state.ratingPromptActiveTab);
    button.setAttribute("aria-selected", button.dataset.ratingTab === state.ratingPromptActiveTab ? "true" : "false");
  });
  const submit = root.querySelector("[data-rating-submit]");
  submit.disabled = !rateable;
  if (state.ratingPendingKeys.has(ratingSubmissionKey(item))) submit.setAttribute("aria-busy", "true");
  else submit.removeAttribute("aria-busy");
  root.querySelectorAll("[data-rating-score]").forEach(button => { button.disabled = !rateable; });
  // Only Bilibili videos have a rating to give: no dead stars or actions for others.
  root.querySelectorAll(".rating-stars, .rating-actions").forEach(node => { node.hidden = Boolean(item) && !item.bvid; });
  const message = root.querySelector("[data-rating-message]");
  if (message) message.textContent = ratingUnavailableText(item);
  // A sending snapshot can arrive after the failure reply. Show what was
  // sent while read-only, keeping a newer choice for a possible retry.
  renderRatingStars(rateable ? state.ratingPromptScore : savedSongRatingScore(item));
}

function renderRatingPromptContent() {
  const root = state.ratingPromptElement;
  if (!root) {
    return;
  }
  const activeItem = activeRatingPromptItem() || {};
  state.ratingPromptItem = activeItem;
  state.ratingPromptBvid = String(activeItem?.bvid || "").trim();

  const content = root.querySelector("[data-rating-content]");
  if (!content || !activeItem) {
    return;
  }
  const bvid = String(activeItem.bvid || "").trim();
  const ownerName = String(activeItem.owner_name || "").trim() || t("rating.unknownOwner");
  const coverUrl = safeHttpUrl(activeItem.cover_url);
  const url = window.BilikaraSongDetail.canonicalBilibiliUrl(activeItem);
  const media = document.createElement("div");
  media.className = "song-detail-hero";
  const cover = document.createElement("div");
  cover.className = "song-detail-cover";
  media.appendChild(cover);
  if (coverUrl) {
    const image = document.createElement("img");
    image.className = "rating-cover";
    image.alt = "";
    image.loading = "lazy";
    image.referrerPolicy = "no-referrer";
    image.src = coverUrl;
    cover.appendChild(image);
  } else {
    const placeholder = document.createElement("div");
    placeholder.className = "rating-cover rating-cover-empty";
    cover.appendChild(placeholder);
  }
  const copy = document.createElement("div");
  copy.className = "song-detail-facts";
  const songTitle = document.createElement("p");
  songTitle.className = "song-detail-title rating-song-title";
  songTitle.textContent = String(activeItem.display_title || activeItem.title || "");
  copy.appendChild(songTitle);
  if (!localVideo?.isLocal(activeItem)) {
    const owner = document.createElement("p");
    owner.className = "rating-owner";
    window.BilikaraSongDetail.renderOwnerLabel(owner, activeItem, ownerName, state.followBrowseData?.owners, t);
    copy.append(owner);
  }
  if (url) {
    const link = document.createElement("a");
    link.className = "rating-link song-detail-bilibili-link";
    link.dataset.i18n = "search.openOnBilibili";
    link.href = url;
    link.target = "_blank";
    link.rel = "noreferrer";
    link.textContent = t("search.openOnBilibili");
    copy.appendChild(link);
  }
  const score = document.createElement("div");
  score.className = "song-detail-metric rating-score";
  score.append(root.querySelector(".rating-stars"));
  copy.appendChild(score);
  media.appendChild(copy);
  content.replaceChildren(media);
  const addUpButton = root.querySelector("[data-rating-add-up]");
  if (addUpButton) {
    const ownerUid = ratingOwnerUid(activeItem);
    addUpButton.disabled = addUpButton.hasAttribute("aria-busy") || !ownerUid;
    addUpButton.dataset.i18n = ownerUid ? "rating.addUp" : "rating.missingUid";
    addUpButton.textContent = t(addUpButton.dataset.i18n);
  }
  syncRatingPromptControls();
}

function setRatingPromptActiveTab(tab) {
  // Pressing the open tab again keeps the stars already picked.
  if (!state.ratingPromptElement || !state.ratingPromptItems?.[tab]?.bvid || tab === state.ratingPromptActiveTab) {
    return;
  }
  state.ratingPromptActiveTab = tab;
  const activeItem = state.ratingPromptItems[tab];
  state.ratingPromptScore = savedSongRatingScore(activeItem);
  state.ratingPromptScoreDirty = false;
  state.ratingPromptItemId = String(activeItem?.id || activeItem?.bvid || "").trim();
  state.ratingPromptSubmissionKey = ratingSubmissionKey(activeItem);
  renderRatingPromptContent();
}

function setRatingOptOut(enabled) {
  state.ratingOptOut = Boolean(enabled);
}

function closeRatingPrompt({ submit = false, restoreFocus = true, trigger = null } = {}) {
  const root = state.ratingPromptElement;
  if (!root) {
    return;
  }
  const promptItem = activeRatingPromptItem();
  const bvid = state.ratingPromptBvid;
  const shouldSubmit = submit && !state.ratingPromptSubmitted && bvid && isItemRateable(activeRatingPromptItem());
  const previousFocus = state.ratingPromptPreviousFocus;
  const returnFocusToDock = state.ratingPromptReturnFocusToDock;
  state.ratingPromptSubmitted = true;

  state.ratingTabSwipe?.destroy();
  root.classList.add("closing");
  root.setAttribute("inert", "");
  root.querySelector('[role="dialog"]')?.setAttribute("aria-modal", "false");

  state.ratingPromptElement = null;
  // The leaving card stays the rating layer (closing) until it is removed.
  state.ratingPromptClosingElement = root;
  state.ratingPromptItem = null;
  state.ratingPromptItems = null;
  state.ratingPromptActiveTab = "current";
  state.ratingPromptItemId = "";
  state.ratingPromptBvid = "";
  state.ratingPromptSubmissionKey = "";
  state.ratingPromptPreviousFocus = null;
  state.ratingPromptReturnFocusToDock = false;
  if (!playbackSheetIsOpen()) unlockPlaybackSheetDocumentScroll();
  syncRemoteShellInert();

  const animation = root.querySelector(".rating-card")?.getAnimations()
    .find((entry) => entry.animationName === "scale-to-center-card");
  const removeRoot = () => {
    root.remove();
    if (state.ratingPromptClosingElement === root) state.ratingPromptClosingElement = null;
    remoteModalClosed("rating");
  };
  if (animation) animation.finished.catch(() => {}).then(removeRoot);
  else removeRoot();

  if (
    restoreFocus
    &&
    returnFocusToDock
    && state.data?.current_item
    && elements.playbackDock
    && !elements.playbackDock.classList.contains("hidden")
  ) {
    elements.playbackDock.focus({ preventScroll: true });
  } else if (
    restoreFocus
    &&
    previousFocus
    && previousFocus.isConnected
    && !root.contains(previousFocus)
    && typeof previousFocus.focus === "function"
  ) {
    previousFocus.focus({ preventScroll: true });
  }

  if (shouldSubmit) {
    submitSongRating({ ...(promptItem || {}), bvid }, state.ratingPromptScore, trigger);
  }
}

function openRatingPrompt(item, { manual = false } = {}) {
  const playId = String(item?.id || "").trim();
  if (!manual && (state.ratingOptOut || state.ratingPromptSeenPlayIds.has(playId))) {
    return;
  }

  const promptItems = ratingPromptItemsForItem(item);
  const currentRateable = isItemRateable(promptItems.current, true);
  const previousRateable = isItemRateable(promptItems.previous, false);

  if (!manual && (!currentRateable && !previousRateable)) {
    return;
  }
  if (
    remoteIdentityModalIsOpen()
    || elements.duplicateDialog?.open
    || elements.castRecoveryDialog?.open
    || elements.historyExportDialog?.open
    || state.bindingSheetOpen
    || state.gatchaFavlistSheetOpen
    || state.poolConfigSheetOpen
    || state.reorderConfirmSheetOpen
  ) {
    return;
  }

  closeRatingPrompt({ submit: false, restoreFocus: false });
  const previousFocus = document.activeElement;
  const returnFocusToDock = false; // Rating overlays the existing playback sheet.

  const defaultTab = firstRatingTab(promptItems);
  const activeItem = promptItems[defaultTab];
  const activePlayId = String(activeItem?.id || activeItem?.bvid || "").trim();


  state.ratingPromptItems = promptItems;
  state.ratingPromptActiveTab = defaultTab;
  state.ratingPromptItem = activeItem;
  state.ratingPromptItemId = activePlayId;
  state.ratingPromptBvid = String(activeItem?.bvid || "").trim();
  state.ratingPromptScore = savedSongRatingScore(activeItem);
  state.ratingPromptScoreDirty = false;
  state.ratingPromptSubmissionKey = activeItem ? ratingSubmissionKey(activeItem) : "";
  state.ratingPromptSubmitted = false;

  const root = document.createElement("div");
  root.className = "rating-modal";

  const backdrop = document.createElement("div");
  backdrop.className = "rating-modal-backdrop";
  backdrop.dataset.ratingClose = "";

  const card = document.createElement("section");
  card.className = "rating-card";
  card.setAttribute("role", "dialog");
  card.setAttribute("aria-modal", "true");
  card.dataset.i18nAriaLabel = "rating.dialogLabel";
  card.setAttribute("aria-label", t("rating.dialogLabel"));

  const closeButton = document.createElement("button");
  closeButton.type = "button";
  closeButton.className = "rating-close";
  closeButton.dataset.ratingClose = "";
  closeButton.dataset.i18nAriaLabel = "rating.closeLabel";
  closeButton.setAttribute("aria-label", t("rating.closeLabel"));
  closeButton.innerHTML = '<svg class="close-icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="m6 6 12 12M18 6 6 18" /></svg>';

  const header = document.createElement("div");
  header.className = "rating-header";
  const title = document.createElement("h2");
  title.className = "song-detail-title rating-title";
  title.dataset.i18n = "rating.title";
  title.textContent = t("rating.title");
  header.append(title, closeButton);

  const content = document.createElement("div");
  content.dataset.ratingContent = "";

  const stars = document.createElement("div");
  stars.className = "rating-stars";
  stars.setAttribute("role", "group");
  stars.dataset.i18nAriaLabel = "rating.scoreLabel";
  stars.setAttribute("aria-label", t("rating.scoreLabel"));
  [1, 2, 3, 4, 5].forEach((score) => {
    const button = document.createElement("button");
    button.type = "button";
    button.dataset.ratingScore = String(score);
    button.setAttribute("aria-label", t("rating.scoreAria", { score }));
    button.textContent = "\u2605";
    stars.appendChild(button);
  });

  const actions = document.createElement("div");
  actions.className = "rating-actions";
  const addUpButton = document.createElement("button");
  addUpButton.type = "button";
  addUpButton.className = "secondary-button";
  addUpButton.dataset.ratingAddUp = "";
  addUpButton.textContent = t("rating.addUp");
  const doneButton = document.createElement("button");
  doneButton.type = "button";
  doneButton.className = "primary-button";
  doneButton.dataset.ratingSubmit = "";
  doneButton.dataset.i18n = "rating.done";
  doneButton.textContent = t("rating.done");
  actions.append(addUpButton, doneButton);

  const tabs = document.createElement("div");
  tabs.className = "rating-tabs";
  tabs.setAttribute("role", "tablist");
  tabs.dataset.i18nAriaLabel = "rating.dialogLabel";
  tabs.setAttribute("aria-label", t("rating.dialogLabel"));
  const previousTab = document.createElement("button");
  previousTab.type = "button";
  previousTab.dataset.ratingTab = "previous";
  previousTab.setAttribute("role", "tab");
  previousTab.disabled = !previousRateable;
  previousTab.dataset.i18n = "rating.previousTab";
  previousTab.textContent = t("rating.previousTab");
  const currentTab = document.createElement("button");
  currentTab.type = "button";
  currentTab.dataset.ratingTab = "current";
  currentTab.setAttribute("role", "tab");
  currentTab.disabled = !currentRateable;
  currentTab.dataset.i18n = "rating.currentTab";
  currentTab.textContent = t("rating.currentTab");
  tabs.append(previousTab, currentTab);

  const message = document.createElement("p");
  message.className = "rating-message";
  message.dataset.ratingMessage = "";
  const body = document.createElement("div");
  body.className = "rating-body";
  body.append(header, tabs, content, stars, actions, message);
  card.append(body);
  root.append(backdrop, card);
  document.body.appendChild(root);
  state.ratingPromptElement = root;
  state.ratingTabSwipe = window.BilikaraSubTabSwipe?.dialog(card, {row: ".rating-tabs",
    moves: "[data-rating-content], .rating-actions, .rating-message", pin: ".rating-stars", travel: 12});
  remoteModalOpened("rating");
  state.ratingPromptPreviousFocus = previousFocus;
  state.ratingPromptReturnFocusToDock = returnFocusToDock;
  lockPlaybackSheetDocumentScroll();
  syncRemoteShellInert();
  renderRatingPromptContent();
  closeButton.focus({ preventScroll: true });
}

function currentPlaybackClockSeconds() {
  const durationSeconds = Math.max(0, Number(state.currentPlaybackClockDurationSeconds || 0));
  if (!(durationSeconds > 0)) {
    return { currentSeconds: 0, durationSeconds: 0 };
  }
  const baseSeconds = Math.max(0, Number(state.currentPlaybackClockBaseSeconds || 0));
  const elapsedSeconds = state.currentPlaybackClockPaused
    ? 0
    : Math.max(0, (Date.now() - Number(state.currentPlaybackClockStartedAt || Date.now())) / 1000);
  return {
    currentSeconds: Math.min(durationSeconds, baseSeconds + elapsedSeconds),
    durationSeconds,
  };
}

function flushPendingAutoRating(playId, itemData) {
  if (!playId) {
    return;
  }
  // itemData may be provided directly (when flushing from the queue, where
  // the item was already removed from pendingAutoRatings). Otherwise look
  // it up in pendingAutoRatings.
  let pending = itemData;
  if (!pending) {
    pending = state.pendingAutoRatings.get(playId);
    if (!pending) {
      ratingLog("flush: no pending for " + playId);
      return;
    }
    state.pendingAutoRatings.delete(playId);
  }
  // If the user already submitted a manual rating, skip the auto-rating.
  const submissionKey = ratingSubmissionKey({ ...pending.item, play_id: playId });
  if (submissionKey && (state.ratingSubmittedKeys.has(submissionKey) || isSongRatingQueued(pending.item))) {
    ratingLog("flush: skipping " + playId + " (user already rated)");
    return;
  }
  submitAutomaticRating(playId, pending.item);
}

// Five stars for a song nobody rated. Every phone sends them; the Host takes one
// per performance, for its singer, and none when somebody rated it by hand. A
// phone in a public room leaves it to the others. Nobody asked for it, so a
// failure is not reported.
function submitAutomaticRating(playId, item) {
  const bvid = String(item?.bvid || "").trim();
  if (!bvid || window.BilikaraRemoteTransport?.mode === "internet") return;
  ratingLog("flush: submitting auto score=5 for " + playId);
  fetch("/api/rating/submit", {
    method: "POST",
    headers: clientHeaders({ "Content-Type": "application/json" }),
    body: JSON.stringify({ session_user_name: ratingSubmissionUserName(item), play_id: playId, bvid, score: 5, automatic: true }),
    keepalive: true,
  }).catch((error) => console.warn("Automatic rating failed:", error));
}

function flushAllPendingAutoRatings() {
  // On session close, flush everything in order: the queue first, then any
  // remaining pending items (the current/last song).
  for (const entry of state.autoRatingFlushQueue.splice(0)) {
    flushPendingAutoRating(entry.playId, entry);
  }
  const playIds = Array.from(state.pendingAutoRatings.keys());
  for (const playId of playIds) {
    flushPendingAutoRating(playId);
  }
}

function maybeUpdateRemoteRatingPrompt(currentItem) {
  renderCurrentRatingButton(currentItem);

  const { currentSeconds, durationSeconds } = currentPlaybackClockSeconds();
  const bvid = String(currentItem?.bvid || "").trim();
  const playId = String(currentItem?.id || bvid).trim();
  // Detect song transition: when the current playId changes, move the
  // previous song's pending auto-rating into the flush queue, then flush
  // the queue head (the oldest un-rated song). Songs that the user already
  // manually rated are removed from the queue at submit time, so the head
  // is always a song that still needs its auto score=5.
  if (playId && state.ratingCurrentPlayId && state.ratingCurrentPlayId !== playId) {
    const prevPlayId = state.ratingCurrentPlayId;
    ratingLog("transition: " + prevPlayId + " -> " + playId
      + " pending=" + Array.from(state.pendingAutoRatings.keys()).join(",")
      + " queue=" + state.autoRatingFlushQueue.map((e) => e.playId).join(","));
    // Move the previous song's pending auto-rating into the flush queue.
    if (state.pendingAutoRatings.has(prevPlayId)) {
      const entry = state.pendingAutoRatings.get(prevPlayId);
      state.pendingAutoRatings.delete(prevPlayId);
      state.autoRatingFlushQueue.push(entry);
      ratingLog("moved " + prevPlayId + " to flush queue (len=" + state.autoRatingFlushQueue.length + ")");
    }
    // Keep the immediate previous song available for manual rating. Flush
    // older songs only after that one-song opportunity has passed.
    while (state.autoRatingFlushQueue.length > 0 && state.autoRatingFlushQueue[0].playId !== prevPlayId) {
      const headEntry = state.autoRatingFlushQueue.shift();
      flushPendingAutoRating(headEntry.playId, headEntry);
    }
  }
  if (playId) {
    state.ratingCurrentPlayId = playId;
  }

  if (!currentItem || !bvid || !playId || !(durationSeconds > 0)) {
    ratingLog("early return: playId=" + playId + " dur=" + durationSeconds + " cur=" + currentSeconds);
    return;
  }

  const ratio = currentSeconds / durationSeconds;
  if (ratio >= remoteRatingPromptThreshold && isItemRateable(currentItem, true) && !isSongRatingQueued(currentItem)
      && serverRatingStatus(currentItem) !== "failed") {
    // Mark as seen so the auto-prompt can fire, but do NOT auto-submit
    // score=5 immediately. Instead, queue it as a pending auto-rating
    // that will be flushed when the next song starts or on session close.
    // This gives the user time to manually rate first.
    if (!state.ratingPromptSeenPlayIds.has(playId)) {
      state.ratingPromptSeenPlayIds.add(playId);
      const ratingItem = { ...currentItem, play_id: playId };
      const submissionKey = ratingSubmissionKey({ ...ratingItem, play_id: playId });
      // Only queue if the user hasn't already submitted a manual rating.
      if (!submissionKey || !state.ratingSubmittedKeys.has(submissionKey)) {
        state.pendingAutoRatings.set(playId, { item: ratingItem, playId });
        ratingLog("queued pending auto for " + playId
          + " pending=" + Array.from(state.pendingAutoRatings.keys()).join(","));
      }
    }
  }
}

function selectedHistoryExportSource() {
  return String(elements.historyExportSource?.value || "played").trim();
}

function selectedHistoryExportPageSize() {
  const pageSize = Number.parseInt(String(elements.historyExportPageSize?.value || "200"), 10);
  return [300, 200, 150, 100, 80, 60, 50].includes(pageSize) ? pageSize : 200;
}

async function downloadHistoryExport(format, source = selectedHistoryExportSource(), pageSize = selectedHistoryExportPageSize()) {
  if (window.BilikaraRemoteTransport?.mode === "internet") {
    throw new Error(t("history.exportLanOnly"));
  }
  const normalizedFormat = String(format || "").trim().toLowerCase();
  const normalizedSource = source;
  const requestedPageSize = Number.parseInt(String(pageSize || "200"), 10);
  const normalizedPageSize = [300, 200, 150, 100, 80, 60, 50].includes(requestedPageSize) ? requestedPageSize : 200;
  if (!["csv", "image"].includes(normalizedFormat)) {
    return;
  }
  if (window.BilikaraRemoteModeExport) {
    return window.BilikaraRemoteModeExport.save(normalizedFormat, normalizedSource, normalizedPageSize);
  }
  const params = new URLSearchParams({
    format: normalizedFormat,
    source: normalizedSource,
    page_size: String(normalizedPageSize),
  });
  const exportUrl = `/api/playlist/export?${params.toString()}`;
  const exportDownload = window.BilikaraExportDownload;
  if (!exportDownload
    || typeof exportDownload.downloadBrowserFile !== "function") {
    throw new Error(t("history.exportFailed"));
  }
  const fallbackFilename = normalizedFormat === "csv"
    ? "bilikara-playlist.csv"
    : "bilikara-playlist.png";
  return exportDownload.downloadBrowserFile(exportUrl, {
    fallbackFilename,
    fallbackMessage: t("history.exportFailed"),
    headers: clientHeaders(),
  });
}

elements.openRatingButton?.addEventListener("click", () => {
  openRatingPrompt(state.data?.current_item, { manual: true });
});

function setHistoryExportMessage(message, isError = false) {
  // Feedback belongs to the toast; the status node is reserved for availability help.
  setAppMessage(message, isError);
}

function openHistoryExportDialog() {
  const dialog = elements.historyExportDialog;
  if (!dialog || dialog.open) return;
  if (window.BilikaraRemoteTransport?.mode === "internet") {
    setHistoryExportMessage(t("history.exportLanOnly"), true);
    return;
  }
  retireTransientPlaybackModalForModal();
  setRemoteMenuOpen(false);
  elements.historyExportRow.hidden = false;
  elements.historyExportStatus.textContent = "";
  historyExportRestoreFocus = true;
  dialog.showModal();
  remoteModalOpened("historyExport");
  lockPlaybackSheetDocumentScroll();
  syncHistoryExportPreview();
  positionVisibleDialog(dialog);
  elements.historyExportClose.focus({ preventScroll: true });
  void loadHistoryExportSessions();
}

// Shared range check (export-download.js), directly below the range field.
let historyExportPreview = null;
function syncHistoryExportPreview() {
  const api = window.BilikaraExportDownload;
  const field = elements.historyExportSource?.closest(".history-export-field");
  if (!api?.createExportPreview || !field) return;
  if (!historyExportPreview) historyExportPreview = api.createExportPreview(document);
  if (historyExportPreview.previousElementSibling !== field) field.after(historyExportPreview);
  const model = elements.historyExportDialog?.open
    ? api.exportPreviewModel(state.data, selectedHistoryExportSource()) : null;
  api.renderExportPreview(historyExportPreview, model, t);
  api.syncExportActions([elements.historyExportImageButton, elements.historyExportCsvButton], model);
}

let historyExportSessionsRequest = 0;
let historyExportRestoreFocus = true;
async function loadHistoryExportSessions() {
  const request = ++historyExportSessionsRequest;
  const select = elements.historyExportSource;
  try {
    const response = await fetch("/api/played-sessions", { headers: clientHeaders() });
    const result = await response.json();
    if (!response.ok || !result.ok || !Array.isArray(result.data)) throw new Error(t("error.requestFailed"));
    if (request !== historyExportSessionsRequest || !elements.historyExportDialog.open) return;
    // Every saved session, as on the Host.
    const selected = select.value;
    select.querySelectorAll("optgroup").forEach((group) => group.remove());
    const group = document.createElement("optgroup");
    group.label = t("history.otherSessions");
    for (const session of result.data) {
      if (!/^played-[^/\\]+\.json$/.test(String(session.id || ""))) continue;
      const option = document.createElement("option");
      option.value = session.id;
      option.textContent = Number.isFinite(session.started_at) && session.started_at > 0
        ? new Date(session.started_at * 1000).toLocaleString(state.language === "zh" ? "zh-CN" : state.language)
        : session.id;
      group.appendChild(option);
    }
    if (group.children.length) select.appendChild(group);
    if ([...select.options].some((option) => option.value === selected)) select.value = selected;
  } catch {
    if (request === historyExportSessionsRequest && elements.historyExportDialog.open) {
      elements.historyExportStatus.textContent = t("history.sessionsLoadFailed");
    }
  }
}

function closeHistoryExportDialog({ restoreFocus = true } = {}) {
  closeRemoteContextualInfo();
  historyExportRestoreFocus = restoreFocus;
  historyExportSessionsRequest += 1;
  const dialog = elements.historyExportDialog;
  if (!dialog?.open || dialog.classList.contains("closing")) return;
  const finish = () => {
    dialog.classList.remove("closing");
    dialog.close();
  };
  if (prefersReducedMotion()) { finish(); return; }
  dialog.classList.add("closing");
  const animation = dialog.getAnimations().find((entry) => entry.animationName === "scale-to-center-card");
  if (animation) animation.finished.then(finish, finish);
  else finish();
}

async function exportHistory(format) {
  return historyExportGuard.run(async () => {
    const source = selectedHistoryExportSource();
    const pageSize = selectedHistoryExportPageSize();
    const sourceLabel = elements.historyExportSource?.selectedOptions?.[0]?.textContent
      || (source === "played" ? t("history.playedSource") : t("history.allSource"));
    setHistoryExportMessage(format === "csv"
      ? t("remote.exportingCsv", { source: sourceLabel })
      : t("remote.exportingImagePaged", { source: sourceLabel, count: pageSize }));
    try {
      const saved = await downloadHistoryExport(format, source, pageSize);
      if (!saved) {
        setHistoryExportMessage("");
        return;
      }
      // The App's save window has already written the file; a browser has only started its download.
      if (window.BilikaraRemoteModeExport) {
        setHistoryExportMessage(format === "csv"
          ? t("history.csvSaved", { source: sourceLabel })
          : t("history.imageSaved", { source: sourceLabel }));
        return;
      }
      setHistoryExportMessage(format === "csv"
        ? t("history.csvDownloadStarted", { source: sourceLabel })
        : t("history.imageDownloadStarted", { source: sourceLabel }));
    } catch (error) {
      setHistoryExportMessage(
        nativeFailureText(error, t("history.exportFailed")),
        true,
      );
    }
  });
}

async function submitAddRequest(url, position, options = {}) {
  const before = state.data, requester = String(options.requesterName || "");
  state.requestedSong = null;
  const data = await apiPost("/api/playlist/add", {
    ...(options.localVideo ? {local_video:options.localVideo} : {url}),
    position,
    requester_name: requester,
    allow_repeat: Boolean(options.allowRepeat),
    selected_video_page: Number.isInteger(options.selectedVideoPage) ? options.selectedVideoPage : undefined,
    selected_audio_pages: Array.isArray(options.selectedAudioPages) ? options.selectedAudioPages : undefined,
  });
  state.requestedSong = window.BilikaraMediaList?.requestedSong(before, data, requester) || null;
  return data;
}

// What was added, for whom and where it stands. The plain sentence is for a
// song that has already left the list again.
function setRequestedMessage(message) {
  setAppMessage(message);
  if (state.requestedSong && elements.toastMessage) window.BilikaraMediaList.showRequested(elements.appToast, elements.toastMessage, state.requestedSong, t);
  state.requestedSong = null;
}

let remoteQuestion = Promise.resolve();
function positionVisibleDialogs() {
  positionVisibleDialog(elements.duplicateDialog);
  positionVisibleDialog(elements.castRecoveryDialog);
  positionVisibleDialog(elements.historyExportDialog);
  if (globalThis.BilikaraLocalVideos?.current) positionVisibleDialog(document.getElementById("local-video-dialog"));
}

// Confine a modal to the visible viewport above the playback dock. One too tall for
// that, on a phone held sideways, may cover the dock: its actions stay in view.
function positionVisibleDialog(dialog) {
  if (!dialog?.open) return;
  const viewport = window.visualViewport;
  const top = viewport?.offsetTop || 0;
  const bottom = top + (viewport?.height || innerHeight);
  const dock = elements.playbackDock?.getBoundingClientRect();
  const limit = dock?.height && dock.top > top + 150 ? Math.min(bottom, dock.top) : bottom;
  dialog.style.setProperty("--visible-top", top + "px");
  dialog.style.setProperty("--visible-height", (limit - top) + "px");
  dialog.style.setProperty("--visible-left", (viewport?.offsetLeft || 0) + "px");
  dialog.style.setProperty("--visible-width", (viewport?.width || innerWidth) + "px");
  if (limit < bottom && dialog.scrollHeight > dialog.clientHeight) {
    dialog.style.setProperty("--visible-height", (bottom - top) + "px");
  }
}

function confirmDuplicateRequest(message) {
  return confirmRemoteAction({ title: "request.duplicateTitle", message, action: "request.duplicateAction" });
}

// Ask in the page: a web view without its own dialogs answers confirm() with "no".
// A question that comes while another one is open waits for its answer.
function confirmRemoteAction(question) {
  const asked = remoteQuestion.then(() => askRemoteQuestion(question));
  remoteQuestion = asked.catch(() => {});
  return asked;
}

function askRemoteQuestion({ title, message, action, danger = false }) {
  const dialog = elements.duplicateDialog;
  closeRemoteContextualInfo();
  const confirm = dialog.querySelector("#duplicate-request-confirm");
  for (const [node, key] of [[dialog.querySelector("#duplicate-request-title"), title], [confirm, action]]) {
    node.dataset.i18n = key;
    node.textContent = t(key);
  }
  confirm.classList.toggle("action-destructive", danger);
  dialog.querySelector("#duplicate-request-message").textContent = message;
  dialog.returnValue = "";
  dialog.showModal();
  remoteModalOpened("duplicate");
  positionVisibleDialogs();
  return new Promise(resolve => {
    dialog.addEventListener("close", () => {
      remoteModalClosed("duplicate");
      resolve(dialog.returnValue === "confirm");
    }, { once: true });
  });
}

async function submitAddRequestWithDuplicateConfirm(url, position, requesterName, options = {}) {
  try {
    return {
      cancelled: false,
      data: await submitAddRequest(url, position, { requesterName, ...options }),
    };
  } catch (error) {
    if (error.code !== "duplicate_session_request") {
      throw error;
    }
    const confirmed = await confirmDuplicateRequest(
      duplicateConfirmMessage(
        error.payload?.duplicate_item,
        error.payload?.session_entry,
        error.payload?.active_item,
      ),
    );
    if (!confirmed) {
      return { cancelled: true, data: null };
    }
    return {
      cancelled: false,
      data: await submitAddRequest(url, position, {
        requesterName,
        allowRepeat: true,
        selectedVideoPage: Number.isInteger(options.selectedVideoPage) ? options.selectedVideoPage : undefined,
        selectedAudioPages: Array.isArray(options.selectedAudioPages) ? options.selectedAudioPages : undefined,
      }),
    };
  }
}

async function fetchState(options = {}) {
  const { force = true } = options;
  const controller = window.BilikaraRemoteTransport?.mode === "internet" ? null : new AbortController();
  const reads = state.lanSnapshotReads || (state.lanSnapshotReads = new Set());
  if (controller) reads.add(controller);
  const timer = controller && window.setTimeout(() => controller.abort(), 4000);
  let response, payload;
  try {
    response = await fetch("/api/state", { headers: clientHeaders(), signal: controller?.signal, cache:"no-store" });
    payload = await response.json();
    if (controller?.signal.aborted) throw new Error(t("error.stateFailed"));
  } finally {
    if (controller) { window.clearTimeout(timer); reads.delete(controller); }
  }
  if (reenterExpiredLocalRemote(response, payload)) return;
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("error.stateFailed"));
  }
  applyStateSnapshot(payload.data, { forceRender: force || !state.data });
  noteRemoteFallbackSuccess();
}

function reenterExpiredLocalRemote(response, payload) {
  if (response.status !== 403 || payload?.code !== "forbidden"
    || window.BilikaraRemoteTransport?.mode === "internet") return false;
  // A native data reset invalidates the device cookie as well as its name.
  // Re-enter through the existing navigation-only LAN handshake before asking
  // for a new name; repeatedly submitting with the retired cookie cannot work.
  if (!state.remoteSessionReentering) {
    state.remoteSessionReentering = true;
    window.location.replace("/remote");
  }
  return true;
}

function clearRemoteConnectionOfflineTimer() {
  if (state.remoteConnectionOfflineTimer === null || state.remoteConnectionOfflineTimer === undefined) {
    return;
  }
  window.clearTimeout(state.remoteConnectionOfflineTimer);
  state.remoteConnectionOfflineTimer = null;
}

function remoteIssueSignatureSet() {
  if (!(state.remoteIssueSignatures instanceof Set)) {
    state.remoteIssueSignatures = new Set();
  }
  return state.remoteIssueSignatures;
}

function reportRemoteIssue(signature, message, isError = true) {
  const normalizedSignature = String(signature || "").trim();
  if (!normalizedSignature || remoteIssueSignatureSet().has(normalizedSignature)) {
    return false;
  }
  remoteIssueSignatureSet().add(normalizedSignature);
  if (typeof setAppMessage === "function") {
    setAppMessage(message, isError, normalizedSignature === "remote-connection-offline");
  }
  return true;
}

function clearRemoteIssue(signature) {
  const normalizedSignature = String(signature || "").trim();
  if (!normalizedSignature) {
    return false;
  }
  const cleared = remoteIssueSignatureSet().delete(normalizedSignature);
  if (cleared && normalizedSignature === "remote-connection-offline" && state.remoteOfflineToast && !state.finishManualReconnect) {
    setAppMessage("");
  }
  return cleared;
}

function clearRemoteIssueByPrefix(prefix, keepSignature = "") {
  const normalizedPrefix = String(prefix || "").trim();
  const normalizedKeepSignature = String(keepSignature || "").trim();
  if (!normalizedPrefix) {
    return 0;
  }
  let cleared = 0;
  for (const signature of remoteIssueSignatureSet()) {
    if (
      signature !== normalizedKeepSignature
      && (signature === normalizedPrefix || signature.startsWith(`${normalizedPrefix}:`))
    ) {
      remoteIssueSignatureSet().delete(signature);
      cleared += 1;
    }
  }
  return cleared;
}

function noteRemoteFallbackSuccess() {
  if (state.remoteReconnectNeedsSnapshot) return;
  clearRemoteConnectionOfflineTimer();
  state.remoteConnectionFailureStartedAt = null;
  clearRemoteIssue("remote-connection-offline");
  if (!state.eventStreamHealthy && typeof setRemoteConnectionPhase === "function") {
    setRemoteConnectionPhase(remoteConnectionRecoveryPhase());
  }
}

function clearStateFallbackTimer() {
  if (!state.autoRefreshTimer) {
    return;
  }
  window.clearTimeout(state.autoRefreshTimer);
  state.autoRefreshTimer = null;
}

function scheduleStateFallbackRefresh(delayMs = stateFallbackRefreshMs) {
  if (
    state.eventStreamHealthy
    || state.autoRefreshTimer
    || state.stateFallbackFetchInFlight
  ) {
    return;
  }
  const boundedDelayMs = Math.max(
    stateFallbackRefreshMs,
    Number(delayMs) || stateFallbackRefreshMs,
  );
  state.autoRefreshTimer = window.setTimeout(() => {
    state.autoRefreshTimer = null;
    return refreshCacheStatusOnly();
  }, boundedDelayMs);
}

async function refreshCacheStatusOnly() {
  if (state.eventStreamHealthy || state.stateFallbackFetchInFlight || state.foregroundProbe) {
    return;
  }
  state.stateFallbackFetchInFlight = true;
  try {
    await fetchState({ force: false });
  } catch (e) {
    noteRemoteFallbackFailure();
  } finally {
    state.stateFallbackFetchInFlight = false;
    if (!state.eventStreamHealthy) {
      scheduleStateFallbackRefresh();
    }
  }
}

function armRemoteConnectionOfflineGrace() {
  if (
    state.remoteConnectionOfflineTimer !== null
    && state.remoteConnectionOfflineTimer !== undefined
  ) {
    return;
  }
  if (state.remoteConnectionFailureStartedAt === null || state.remoteConnectionFailureStartedAt === undefined) {
    return;
  }
  const graceMs = typeof remoteConnectionOfflineGraceMs === "number"
    ? remoteConnectionOfflineGraceMs
    : 3000;
  const startedAt = state.remoteConnectionFailureStartedAt;
  state.remoteConnectionOfflineTimer = window.setTimeout(() => {
    state.remoteConnectionOfflineTimer = null;
    if (
      state.eventStreamHealthy || state.lanDisplaySuspended || state.foregroundProbe || state.foregroundWindow
      || state.remoteConnectionFailureStartedAt !== startedAt
    ) {
      return;
    }
    if (typeof setRemoteConnectionPhase === "function") {
      setRemoteConnectionPhase("offline");
    }
    reportRemoteIssue("remote-connection-offline", t("remote.connectionOfflineToast"));
  }, graceMs);
}

function noteRemoteFallbackFailure() {
  if (state.eventStreamHealthy) {
    return;
  }
  if (remoteIssueSignatureSet().has("remote-connection-offline")) {
    if (typeof setRemoteConnectionPhase === "function") {
      setRemoteConnectionPhase("offline");
    }
    return;
  }
  if (state.remoteConnectionFailureStartedAt === null || state.remoteConnectionFailureStartedAt === undefined) {
    state.remoteConnectionFailureStartedAt = Date.now();
  }
  if (typeof setRemoteConnectionPhase === "function") {
    setRemoteConnectionPhase(remoteConnectionRecoveryPhase());
  }
  armRemoteConnectionOfflineGrace();
}

function currentStateRevision(snapshot = state.data) {
  const revision = Number(snapshot?.state_revision || 0);
  return Number.isFinite(revision) && revision >= 0 ? revision : 0;
}

// Revisions are ordered only within a Host lifetime. Remember retired epochs
// so an old HTTP response cannot roll the page back after SSE reconnects.
function stateEpochTransition(snapshot) {
  const next = typeof snapshot?.state_epoch === "string" ? snapshot.state_epoch : "";
  const current = typeof state.data?.state_epoch === "string" ? state.data.state_epoch : "";
  if (state.retiredStateEpochs?.has(next) || (current && !next)) return "stale";
  return next && next !== current ? "restart" : "same";
}

const CACHE_VOLATILE_ITEM_KEYS = new Set([
  "cache_activity_at",
  "cache_download_current_bytes",
  "cache_download_total_bytes",
  "cache_download_tracks",
  "cache_message",
  "cache_progress",
  "cache_size_bytes",
]);

function stableItemForRenderSignature(item) {
  if (!item || typeof item !== "object") {
    return item || null;
  }
  const stableItem = { ...item };
  CACHE_VOLATILE_ITEM_KEYS.forEach((key) => {
    delete stableItem[key];
  });
  return stableItem;
}

function stableSnapshotForRenderSignature(snapshot) {
  if (!snapshot || typeof snapshot !== "object") {
    return null;
  }
  const {
    app_update: _appUpdate,
    bbdown: _bbdown,
    cache_policy: _cachePolicy,
    ffmpeg: _ffmpeg,
    player_status: _playerStatus,
    played_stats_revision: _playedStatsRevision,
    state_revision: _stateRevision,
    revision: _revision,
    updated_at: _updatedAt,
    capabilities,
    ...renderedData
  } = snapshot;
  // Only the statistics sheet follows stats_v2, through its own sync.
  const { stats_v2: _statsV2, ...renderedCapabilities } = capabilities || {};
  return {
    ...renderedData,
    capabilities: renderedCapabilities,
    current_item: stableItemForRenderSignature(renderedData.current_item),
    playlist: Array.isArray(renderedData.playlist)
      ? renderedData.playlist.map(stableItemForRenderSignature)
      : renderedData.playlist,
  };
}

function renderSignatureForSnapshot(snapshot) {
  const stableSnapshot = stableSnapshotForRenderSignature(snapshot);
  return stableSnapshot ? JSON.stringify(stableSnapshot) : "";
}

function playerStatusSignature(snapshot) {
  return JSON.stringify(snapshot?.player_status || null);
}

function scheduleRender() {
  if (state.renderDebounceTimer) {
    clearTimeout(state.renderDebounceTimer);
  }
  state.renderDebounceTimer = setTimeout(() => {
    state.renderDebounceTimer = null;
    try {
      render();
      state.remoteLastRenderedGeneration = state.data?.playback_generation;
    } catch (error) {
      reportNativeRemoteConnection("render_error");
      throw error;
    }
  }, 50);
}

function renderCacheStatusOnly(previousSnapshot = null) {
  const currentItem = state.data?.current_item;
  const items = [currentItem, ...(state.data?.playlist || [])];
  const identity = JSON.stringify([state.data?.state_epoch, ...items.filter(Boolean).map(item =>
    [item.item_incarnation_id, item.cache_status])]);
  const now = Date.now();
  const elapsed = now - (state.cacheProgressPaintAt || 0);
  let playbackPainted = false;
  if (identity !== state.cacheProgressPaintIdentity || elapsed >= 1000) {
    window.clearTimeout(state.cacheProgressPaintTimer);
    state.cacheProgressPaintTimer = null;
    state.cacheProgressPaintIdentity = identity;
    state.cacheProgressPaintAt = now;
    state.localPreparation?.sync();
    if (currentItem) {
      renderCurrentPlaybackState(currentItem);
      playbackPainted = true;
    }
    renderQueueCacheStatus(Array.isArray(state.data?.playlist) ? state.data.playlist : []);
  } else {
    // A restarted split clears its old percentage immediately. Its own timer
    // still limits increasing samples across both cache and full renders.
    state.localPreparation?.refresh();
    if (!state.cacheProgressPaintTimer) {
      state.cacheProgressPaintTimer = window.setTimeout(() => {
        state.cacheProgressPaintTimer = null;
        renderCacheStatusOnly(state.data);
      }, Math.max(1, 1000 - elapsed));
    }
  }
  if (playerStatusSignature(previousSnapshot) !== playerStatusSignature(state.data)) {
    // Seek/pause/duration acknowledgements must not wait for the cache display.
    if (currentItem?.cache_status === "ready" && !playbackPainted) renderCurrentPlaybackState(currentItem);
    renderPlayerControls(currentItem, frontendPlaybackMode(state.data?.playback_mode));
  }
}

function applyStateSnapshot(snapshot, { forceRender = false } = {}) {
  if (!snapshot || typeof snapshot !== "object") {
    return false;
  }
  const epochTransition = stateEpochTransition(snapshot);
  if (epochTransition === "stale") return false;
  if (epochTransition === "restart") {
    if (!state.retiredStateEpochs) state.retiredStateEpochs = new Set();
    if (state.data?.state_epoch) state.retiredStateEpochs.add(state.data.state_epoch);
    forceRender = true;
  }
  const nextRevision = currentStateRevision(snapshot);
  const currentRevision = currentStateRevision(state.data);
  if (state.data && epochTransition !== "restart") {
    // forceRender requests a redraw, never permission to roll state back.
    if (nextRevision < currentRevision
      || (!forceRender && nextRevision > 0 && nextRevision === currentRevision)) {
      return false;
    }
  }
  const previousSnapshot = state.data;
  const nextRenderSignature = renderSignatureForSnapshot(snapshot);
  const shouldRender = forceRender
    || !state.data
    || nextRenderSignature !== state.dataRenderSignature;
  const cacheFailure = [snapshot.current_item, ...(snapshot.playlist || [])].find((item) => {
    if (!item || item.cache_status !== "failed" || (!String(item.cache_message).includes("下载需要登录 Bilibili")
      && !globalThis.BilikaraPartSelector?.extractionMessage?.(item.cache_message))) return false;
    const previous = [state.data?.current_item, ...(state.data?.playlist || [])]
      .find((entry) => entry?.item_incarnation_id === item.item_incarnation_id);
    return !previous || previous.cache_status !== "failed" || previous.cache_message !== item.cache_message;
  });
  if (cacheFailure) setAppMessage(localizedCacheMessage(cacheFailure.cache_message, "failed"), true);
  globalThis.BilikaraPlayStats?.sync(state.data, snapshot);
  state.data = snapshot;
  globalThis.BilikaraLocalVideos?.sync(snapshot);
  // The Host names the sessions of an export by what this Remote may see. The
  // report mark includes archived plays, so a library without local videos keeps
  // its selection.
  const offersLocal = ({capabilities}) => capabilities?.local_videos === 1;
  if (previousSnapshot
      && (offersLocal(previousSnapshot) !== offersLocal(snapshot)
        || (epochTransition === "restart" && offersLocal(previousSnapshot))
        || Boolean(previousSnapshot.played_export_preview) !== Boolean(snapshot.played_export_preview))
      && (!snapshot.played_stats_revision || previousSnapshot.played_stats_revision !== snapshot.played_stats_revision)) {
    historyExportSessionsRequest++;
    elements.historyExportSource?.querySelectorAll("optgroup").forEach(group => group.remove());
    if (elements.historyExportDialog?.open) void loadHistoryExportSessions();
  }
  syncRemoteEarMonitor(snapshot);
  const volumeControl = globalThis.BilikaraVolumeControl;
  volumeControl?.refreshAutomatic(elements.remoteVolumeSlider);
  const songChanged = epochTransition === "restart"
    || previousSnapshot?.current_item?.item_incarnation_id !== snapshot.current_item?.item_incarnation_id;
  const receiverConnection = volumeControl?.receiverConnection(snapshot.media_output) ?? null;
  const receiverChanged = epochTransition === "restart"
    || (volumeControl?.receiverConnection(previousSnapshot?.media_output) ?? null) !== receiverConnection;
  const localSongChanged = songChanged && receiverConnection === null;
  const volumeUnavailable = volumeControl?.networkVolumeUnavailable(snapshot.media_output);
  const receiverSuspended = receiverConnection !== null && volumeUnavailable
    && !volumeControl.networkVolumeUnavailable(previousSnapshot?.media_output);
  if (localSongChanged || receiverChanged || receiverSuspended || (state.remoteVolumeCommitTimer && volumeUnavailable)) {
    clearRemoteVolumeCommitTimer();
    state.remoteVolumeSaveSeq += 1;
    state.remoteSettingsEchoSuppressUntil = 0;
    state.remoteLocalVolumePercent = null;
    state.remoteLocalMuted = null;
  }
  if (songChanged) {
    // The Host starts every song at its own pitch: neither the value just
    // pressed nor its late reply belongs to this one.
    state.remoteKeyShiftSaveSeq += 1;
    state.remoteKeyShiftEchoSuppressUntil = 0;
    state.remoteLocalKeyShift = null;
  }
  if (localSongChanged) {
    volumeControl?.resetForSong(elements.remoteVolumeSlider, snapshot.player_settings.volume_percent);
  }
  const programChanged = Boolean(
    previousSnapshot
    && previousSnapshot.playback_generation !== snapshot.playback_generation
  );
  if (programChanged || !currentPlayerStatus(snapshot.current_item, snapshot)) {
    clearCurrentPlaybackClock();
  }
  syncRemoteIdentityWithSnapshot(snapshot);
  scheduleFavlistBrowseReloadFromState(previousSnapshot, snapshot);
  if (JSON.stringify(previousSnapshot?.gatcha) !== JSON.stringify(snapshot.gatcha)) {
    renderSourceManagementControls();
  }

  // 简单的渲染防抖，合并 50ms 内的多次状态变更（如切歌时的密集事件）
  if (shouldRender) {
    state.dataRenderSignature = nextRenderSignature;
    scheduleRender();
  } else if (!state.renderDebounceTimer) {
    renderCacheStatusOnly(previousSnapshot);
  }

  return true;
}

function clearEventStreamReconnectTimer() {
  if (!state.eventStreamReconnectTimer) {
    return;
  }
  window.clearTimeout(state.eventStreamReconnectTimer);
  state.eventStreamReconnectTimer = null;
}

function closeEventStream() {
  window.clearTimeout(state.eventStreamWatchdog);
  state.eventStreamWatchdog = null;
  clearEventStreamReconnectTimer();
  state.eventStreamHealthy = false;
  if (!state.eventSource) {
    return;
  }
  state.eventSource.close();
  state.eventSource = null;
}

function reportNativeRemoteConnection(event, receivedRevision = null) {
  // SSE is public before registration; this endpoint requires a requester.
  // applyRemoteIdentity reports an already healthy stream after admission.
  if (!state.remoteIdentity?.registered || !state.data?.capabilities?.event_heartbeat) return;
  // Fixed measurements only, no title/user, cookie, invite or arbitrary error.
  fetch("/api/remote/connection-diagnostic", {
    method: "POST", headers: {...clientHeaders(), "Content-Type":"application/json"},
    body: JSON.stringify({event, revision:currentStateRevision(), received_revision:receivedRevision,
      playback_generation:state.data?.playback_generation,
      rendered_generation:state.remoteLastRenderedGeneration,
      stream_state:state.eventSource?.readyState ?? 2,
      age_ms:Math.max(0, Date.now() - (state.eventStreamLastFrameAt || Date.now())),
      visible:document.visibilityState === "visible"}),
  }).catch(() => {});
}

function armNativeEventStreamWatchdog(source) {
  state.eventStreamLastFrameAt = Date.now();
  if (!state.data?.capabilities?.event_heartbeat) return;
  window.clearTimeout(state.eventStreamWatchdog);
  state.eventStreamWatchdog = window.setTimeout(() => {
    if (state.eventSource !== source) return;
    if (state.foregroundProbe) return;
    if (!document.hidden && Date.now() - state.eventStreamLastFrameAt > nativeEventStreamDeadlineMs + 5000) {
      void recoverLanForeground();
      return;
    }
    reportNativeRemoteConnection("stale");
    // A silently stalled stream is lost like an erroring one.
    window.BilikaraKtvRemote?.away();
    closeEventStream();
    setRemoteConnectionPhase("reconnecting");
    // Read-only local Host snapshot; never trigger a media/library refresh.
    refreshCacheStatusOnly();
    scheduleEventStreamReconnect();
  }, nativeEventStreamDeadlineMs);
}

function eventStreamReconnectDelayMs(baseDelayMs, randomValue = Math.random()) {
  const baseDelay = Math.max(
    eventStreamInitialRetryMs,
    Math.min(eventStreamMaxRetryMs, Number(baseDelayMs) || eventStreamInitialRetryMs),
  );
  const jitterSpan = Math.max(250, Math.round(baseDelay * eventStreamRetryJitterRatio));
  const lowerBound = baseDelay >= eventStreamMaxRetryMs
    ? Math.max(eventStreamInitialRetryMs, baseDelay - jitterSpan)
    : baseDelay;
  const upperBound = baseDelay >= eventStreamMaxRetryMs
    ? baseDelay
    : Math.min(eventStreamMaxRetryMs, baseDelay + jitterSpan);
  const boundedRandom = Math.max(0, Math.min(1, Number(randomValue) || 0));
  return Math.round(lowerBound + ((upperBound - lowerBound) * boundedRandom));
}

function scheduleEventStreamReconnect() {
  clearEventStreamReconnectTimer();
  const baseDelayMs = state.eventStreamRetryMs;
  const delayMs = eventStreamReconnectDelayMs(baseDelayMs);
  state.eventStreamReconnectTimer = window.setTimeout(() => {
    state.eventStreamReconnectTimer = null;
    if (!state.foregroundProbe) connectStateStream();
  }, delayMs);
  state.eventStreamRetryMs = Math.min(eventStreamMaxRetryMs, baseDelayMs * 2);
  return delayMs;
}

function eventStreamStateIsCurrent(snapshot) {
  if (
    !snapshot
    || typeof snapshot !== "object"
    || Array.isArray(snapshot)
    || !Object.prototype.hasOwnProperty.call(snapshot, "state_revision")
  ) {
    return false;
  }
  const nextRevision = Number(snapshot.state_revision);
  if (!Number.isFinite(nextRevision) || nextRevision < 0) {
    return false;
  }
  const epochTransition = stateEpochTransition(snapshot);
  return epochTransition !== "stale"
    && (epochTransition === "restart" || !state.data || nextRevision >= currentStateRevision());
}

function remoteConnectionRecoveryPhase() {
  return state.remoteConnectionPhase === "connecting" && !state.eventStreamHealthy
    ? "connecting"
    : "reconnecting";
}

function startLanRecoveryWindow() {
  if (state.lanDisplaySuspended || state.foregroundWindow || state.lanRecoveryFailed) return;
  state.foregroundWindow = window.setTimeout(() => {
    state.foregroundWindow = null;
    if (state.lanDisplaySuspended || state.eventStreamHealthy) return;
    state.lanRecoveryFailed = true;
    setRemoteConnectionPhase("offline");
    setAppMessage(t("remote.resumeLanFailed"), true, true);
  }, 30_000);
}

function connectStateStream() {
  const recoveryPhase = remoteConnectionRecoveryPhase();
  if (typeof window.EventSource !== "function") {
    state.eventStreamHealthy = false;
    if (typeof setRemoteConnectionPhase === "function") {
      setRemoteConnectionPhase(recoveryPhase);
    }
    scheduleStateFallbackRefresh();
    return;
  }
  closeEventStream();
  if (typeof setRemoteConnectionPhase === "function") {
    setRemoteConnectionPhase(recoveryPhase);
  }
  const ktvSeq = Number(window.BilikaraKtvRemote?.presenceSeq?.()) || 0;
  // A weak page key keeps the immediate-retirement mode: no rebinding.
  const pageKey = state.clientId.startsWith("weak-") ? "" : state.clientId;
  const source = new window.EventSource(`/api/events?client_id=${encodeURIComponent(pageKey)}&ktv_seq=${ktvSeq}`);
  state.eventSource = source;
  if (window.BilikaraRemoteTransport?.mode !== "internet") {
    state.eventStreamWatchdog = window.setTimeout(() => {
      if (state.eventSource !== source || state.eventStreamHealthy) return;
      startLanRecoveryWindow();
      streamLost();
    }, 8000);
  }
  source.addEventListener("local_video", event => {
    if (state.eventSource !== source || !state.remoteIdentity.registered || window.BilikaraRemoteTransport?.mode === "internet") return;
    try { window.BilikaraLocalVideos?.current?.receive(JSON.parse(event.data)); } catch { /* Malformed private frame. */ }
  });
  source.addEventListener("ktv", event => {
    if (state.eventSource!==source) return;
    try {window.BilikaraKtvRemote?.presence(JSON.parse(event.data));} catch { /* malformed private frame */ }
  });
  scheduleStateFallbackRefresh();

  source.addEventListener("state", (event) => {
    if (state.eventSource !== source) {
      return;
    }
    try {
      const snapshot = JSON.parse(event.data);
      const confirmsCurrentState = eventStreamStateIsCurrent(snapshot);
      applyStateSnapshot(snapshot);
      if (!confirmsCurrentState) {
        reportNativeRemoteConnection("out_of_order", Number(snapshot.state_revision));
        return;
      }
      const firstFrame = !state.eventStreamHealthy;
      if (firstFrame) reportNativeRemoteConnection("connected");
      state.eventStreamHealthy = true;
      if (window.BilikaraRemoteTransport?.mode !== "internet") {
        if (firstFrame && state.retryIdentityOnConnect && !state.remoteIdentityChecking) {
          void fetchRemoteIdentity();
        }
        window.clearTimeout(state.eventStreamWatchdog);
        window.clearTimeout(state.foregroundWindow);
        state.foregroundWindow = null;
        if (state.lanRecoveryFailed) {
          state.lanRecoveryFailed = false;
          setAppMessage("");
          closeRescanForRecovery();
        }
        state.finishManualReconnect?.(true);
        state.remoteReconnectNeedsSnapshot = false;
      }
      armNativeEventStreamWatchdog(source);
      state.eventStreamRetryMs = eventStreamInitialRetryMs;
      clearStateFallbackTimer();
      clearRemoteConnectionOfflineTimer();
      state.remoteConnectionFailureStartedAt = null;
      clearRemoteIssue("remote-connection-offline");
      if (typeof setRemoteConnectionPhase === "function") {
        setRemoteConnectionPhase("connected");
      }
      // Account statistics alone wait for a snapshot of this connection.
      if (!event.replayed) globalThis.BilikaraPlayStats?.confirm(true);
    } catch {
      reportNativeRemoteConnection("invalid_state");
      // Ignore malformed events and wait for the next valid snapshot.
    }
  });

  source.addEventListener("heartbeat", (event) => {
    if (state.eventSource !== source || !state.eventStreamHealthy) return;
    try {
      const revision = JSON.parse(event.data).state_revision;
      if (revision === currentStateRevision()) armNativeEventStreamWatchdog(source);
      // A missing state frame must not be hidden by a newer heartbeat.
    } catch { /* Invalid heartbeats cannot extend the liveness deadline. */ }
  });

  function streamLost() {
    if (state.eventSource !== source) {
      return;
    }
    // A dropped stream is not leaving: Rust keeps the KTV presence through a
    // bounded grace and the reconnecting stream rebinds to it.
    window.BilikaraKtvRemote?.away();
    if (window.BilikaraRemoteTransport?.mode !== "internet") state.finishManualReconnect?.(false);
    const nextPhase = remoteConnectionRecoveryPhase();
    closeEventStream();
    if (typeof setRemoteConnectionPhase === "function") {
      setRemoteConnectionPhase(nextPhase);
    }
    const reconnectDelayMs = scheduleEventStreamReconnect();
    scheduleStateFallbackRefresh(reconnectDelayMs + stateFallbackRefreshMs);
  }
  source.addEventListener("error", streamLost);
}

// Songs from a video of the Host on their way through the queue. Their lists and
// requests are in local-videos.js.
const localVideo = window.BilikaraLocalVideoPlayback;
state.localPreparation = localVideo?.preparationDisplay(() => state.data, item => {
  if (item === state.data.current_item) syncCurrentCacheState(item);
  else renderQueueCacheStatus(state.data.playlist);
});

async function searchGatchaCache(query, {offset = 0, limit = 18} = {}) {
  const normalizedQuery = String(query || "").trim();
  const response = await fetch(`/api/gatcha/search?q=${encodeURIComponent(normalizedQuery)}&offset=${offset}&limit=${limit}`, {
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("error.searchFailed"));
  }
  return {...payload.data, items: Array.isArray(payload.data?.items) ? payload.data.items : []};
}

async function searchCatalog(query, {offset = 0, limit = 80} = {}) {
  const normalizedQuery = String(query || "").trim();
  const params = new URLSearchParams();
  params.set("q", normalizedQuery);
  params.set("limit", String(limit));
  params.set("offset", String(offset));
  const response = await fetch(`/api/catalog/search?${params.toString()}`, {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("error.sharedSearchFailed"));
  }
  return {...payload.data, items: Array.isArray(payload.data?.items) ? payload.data.items : []};
}


async function fetchD1Browse({ kind = "name", letter = "", query = "", tag = "", locale = "", limit = 100, offset = 0 } = {}) {
  const params = new URLSearchParams();
  params.set("kind", kind === "artist" ? "artist" : "name");
  params.set("offset", String(offset));
  params.set("limit", String(limit));
  const normalizedLetter = String(letter || "").trim().toUpperCase();
  const normalizedQuery = String(query || "").trim();
  const normalizedTag = String(tag || "").trim();
  const normalizedLocale = String(locale || "").trim();
  if (normalizedLetter) {
    params.set("letter", normalizedLetter);
  }
  if (normalizedQuery) {
    params.set("q", normalizedQuery);
  }
  if (normalizedTag) {
    params.set("tag", normalizedTag);
  }
  if (normalizedLocale) {
    params.set("locale", normalizedLocale);
  }
  const response = await fetch(`/api/d1/browse?${params.toString()}`, {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("error.sharedSearchFailed"));
  }
  return payload.data || { kind, letter: normalizedLetter, query: normalizedQuery, tag: normalizedTag, tags: [], items: [] };
}

function uniqueD1BrowseTags(tags) {
  const seen = new Set();
  return (Array.isArray(tags) ? tags : []).reduce((results, value) => {
    const tag = String(value || "").trim();
    if (tag && !seen.has(tag)) {
      seen.add(tag);
      results.push(tag);
    }
    return results;
  }, []);
}

async function fetchD1CategoryBrowse({ tags = [], query = "", offset = 0, limit = 100 } = {}) {
  const params = new URLSearchParams();
  const normalizedTags = uniqueD1BrowseTags(tags);
  normalizedTags.forEach((tag) => {
    params.append(categoryBrowseUsesFullFieldSearch(tag) ? "tag" : "tag45", tag);
  });
  params.set("limit", String(limit));
  params.set("offset", String(offset));
  const normalizedQuery = String(query || "").trim();
  if (normalizedQuery) {
    params.set("q", normalizedQuery);
  }
  const response = await fetch(`/api/d1/category-browse?${params.toString()}`, {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw window.BilikaraCatalogCategories.browseError(response.status, payload, t, localizedApiMessage);
  }
  return payload.data || {
    tags: normalizedTags,
    query: normalizedQuery,
    offset,
    limit,
    items: [],
    has_more: false,
    next_offset: offset,
  };
}

async function fetchGatchaBrowse(uid = "", query = "", { offset = 0, limit = 100 } = {}) {
  const params = new URLSearchParams();
  const normalizedUid = String(uid || "").trim();
  const normalizedQuery = String(query || "").trim();
  if (normalizedUid) {
    params.set("uid", normalizedUid);
  }
  if (normalizedQuery) {
    params.set("q", normalizedQuery);
  }
  params.set("offset", String(offset));
  params.set("limit", String(limit));
  const queryString = params.toString();
  const response = await fetch(`/api/gatcha/browse${queryString ? `?${queryString}` : ""}`, {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("error.browseFailed"));
  }
  return payload.data || { owners: [], items: [] };
}

async function fetchGatchaFavlistBrowse(
  folderId = "",
  query = "",
  { offset = 0, limit = 100 } = {},
) {
  const params = new URLSearchParams();
  const normalizedFolderId = String(folderId || "").trim();
  const normalizedQuery = String(query || "").trim();
  if (normalizedFolderId) {
    params.set("folder_id", normalizedFolderId);
  }
  if (normalizedQuery) {
    params.set("q", normalizedQuery);
  }
  params.set("offset", String(offset));
  params.set("limit", String(limit));
  const queryString = params.toString();
  const response = await fetch(`/api/gatcha/favlist/browse${queryString ? `?${queryString}` : ""}`, {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("error.browseFailed"));
  }
  return payload.data || { folders: [], items: [] };
}

async function fetchPoolConfig() {
  const response = await fetch("/api/gatcha/pool-config", {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("gatcha.poolLoadFailed"));
  }
  return payload.data || {};
}

async function savePoolConfig(payload) {
  return apiPost("/api/gatcha/pool-config", payload);
}

async function previewGatchaUid(uid) {
  return apiPost("/api/gatcha/uids/preview", { uid: String(uid || "").trim() });
}

async function addGatchaUid(uid) {
  return apiPost("/api/gatcha/uids/add", {
    uid: String(uid || "").trim(),
    queue: Boolean(state.data?.capabilities?.source_queue),
  });
}

async function refreshGatchaCache() {
  return apiPost("/api/gatcha/refresh");
}

async function previewGatchaFavlist(uid) {
  return apiPost("/api/gatcha/favlist/preview", { uid: String(uid || "").trim() });
}

async function pullGatchaFavlist(uid, folderIds = [], folders = []) {
  return apiPost("/api/gatcha/favlist", {
    queue: Boolean(state.data?.capabilities?.source_queue),
    uid: String(uid || "").trim(),
    folder_ids: Array.isArray(folderIds) ? folderIds : [],
    ...(state.data?.capabilities?.source_queue_titles ? {
      folder_titles: Object.fromEntries(folders.filter(folder => folderIds.includes(String(folder.id || folder.folder_id)))
        .map(folder => [String(folder.id || folder.folder_id).split(":").pop(), String(folder.title || "").trim().slice(0, 200)])),
    } : {}),
  });
}

function gatchaTaskBusy() {
  return Boolean(state.data?.gatcha?.busy || state.data?.gatcha?.background_busy);
}

function gatchaSourceBusy() {
  return gatchaTaskBusy() && !state.data?.capabilities?.source_queue;
}

function localizedGatchaTaskMessage(message, status = "") {
  const raw = String(message || "").trim();
  if (!raw) {
    if (status === "success") {
      return t("gatcha.refreshDone");
    }
    if (status === "partial") {
      return t("gatcha.refreshPartial");
    }
    if (status === "failed") {
      return t("gatcha.refreshFailed");
    }
    return "";
  }
  if (raw.includes("拉取任务执行中")) {
    return t("gatcha.busyFallback");
  }
  if (raw.includes("部分更新")) {
    return t("gatcha.refreshPartial");
  }
  if (raw.includes("更新完成") || raw.includes("重建完成")) {
    return t("gatcha.refreshDone");
  }
  if (raw.includes("更新失败")) {
    return t("gatcha.refreshFailed");
  }
  if (raw.includes("正在重建") || raw.includes("更新中")) {
    return t("gatcha.refreshingBackground");
  }
  return raw;
}

function gatchaTaskBusyMessage() {
  return localizedGatchaTaskMessage(state.data?.gatcha?.message, "running") || t("gatcha.busyFallback");
}

function syncGatchaTaskTerminalMessage() {
  const task = state.data?.gatcha;
  if (!task) return;
  const changedSources = window.BilikaraSourceStatus?.takeSourceChanges?.(task) || [];
  const completed = window.BilikaraSourceStatus?.takeCompletion(task,
    state.gatchaUidSaving || state.gatchaRefreshSaving || state.gatchaFavlistSaving);
  if (!completed && !changedSources.length) return;
  if (completed) {
    const status = String(task.last_status || "");
    const fallback =
      status === "success"
        ? t("gatcha.refreshDone")
        : status === "partial"
          ? t("gatcha.refreshPartial")
          : t("gatcha.refreshFailed");
    const operation = task.last_result?.operation;
    const message = operation === "source_order" ? t("sources.orderSaved")
      : operation === "source_cleanup" ? t(status === "partial" ? "sources.removedCleanupPending" : "sources.cleanupDone")
      : ["remove_source", "remove_sources"].includes(operation)
        ? t(status === "partial" ? "sources.removedCleanupPending" : "sources.removedLocal")
        : localizedGatchaTaskMessage(task.last_message, status) || fallback;
    // The cause arrives in the Host's own words, and may only repeat the outcome.
    const cause = task.last_error ? nativeFailureText({message: task.last_error}, "") : "";
    const detail = cause && cause !== message ? `${message} ${cause}` : message;
    if (!window.BilikaraSourceStatus.showSharingResult(elements.favlistBrowseMessage, detail, task.last_result, t)) {
      setGatchaUidMessage(detail, status !== "success");
    }
  }
  // Each committed source becomes visible while the rest of the batch runs.
  if ((completed || changedSources.includes("uids")) && (state.followBrowseData || state.followBrowseLoading)) window.BilikaraSourceStatus?.queueReload("uids", () => !state.followBrowseLoading, () => {
    state.sourcesFollowBrowseRenderSignature = "";
    void loadFollowBrowse({uid:state.followBrowseSelectedUid,
      query:String(state.followBrowseData?.query || ""), keepQuery:true});
  });
  if ((completed || changedSources.includes("favorites")) && (state.favlistBrowseData || state.favlistBrowseLoading)) window.BilikaraSourceStatus?.queueReload("favorites", () => !state.favlistBrowseLoading, () => {
    state.favlistBrowseRenderSignature = "";
    void loadFavlistBrowse({folderId:state.favlistBrowseSelectedFolderId,
      query:String(state.favlistBrowseData?.query || ""), keepQuery:true});
  });
}

function gatchaUidResultMessage(result, fallbackUid = "") {
  if (result?.queued) return t(result.duplicate ? "gatcha.sourceAlreadyQueued" : "gatcha.sourceQueued");
  const cache = result?.cache || {};
  const addedCount = Number(cache.added_count || 0);
  const totalCount = Number(cache.total_count || 0);
  const resultKey = cache.mode === "incremental" ? "gatcha.uidResultLatest" : "gatcha.uidResultAll";
  const ownerLabel = result?.name ? t("gatcha.ownerName", { name: result.name }) : `UID ${result?.uid || fallbackUid}`;
  const listAction = result?.added ? t("gatcha.addedToFollow") : t("gatcha.alreadyFollowed");
  return t(resultKey, {
    owner: ownerLabel,
    action: listAction,
    added: addedCount,
    total: totalCount,
  });
}

function hideSearchResults() {
  elements.searchResults.innerHTML = "";
  elements.searchResults.classList.add("hidden");
  hideRemoteResultPager(elements.searchResults);
}

function hideSharedSearchResults() {
  if (!elements.sharedSearchResults) {
    return;
  }
  elements.sharedSearchResults.innerHTML = "";
  elements.sharedSearchResults.classList.add("hidden");
  hideRemoteResultPager(elements.sharedSearchResults);
}

function searchResultOwnerName(item) {
  return String(item?.owner_name || item?.author || "").trim();
}

function firstSearchResultValue(item, keys) {
  for (const key of keys) {
    const value = String(item?.[key] ?? "").trim();
    if (value) {
      return value;
    }
  }
  return "";
}

function searchResultCoverUrl(item) {
  const coverUrl = firstSearchResultValue(item, ["cover_url", "cover", "pic", "pic_url", "thumbnail"]);
  return window.BilikaraSongDetail?.normalizeBilibiliImageUrl?.(coverUrl) || coverUrl;
}

function formatSearchDuration(value) {
  const raw = String(value ?? "").trim();
  if (!raw) {
    return "";
  }
  if (raw.includes(":")) {
    return raw;
  }
  const totalSeconds = Number(raw);
  if (!Number.isFinite(totalSeconds) || totalSeconds < 0) {
    return raw;
  }
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = Math.floor(totalSeconds % 60);
  const paddedSeconds = String(seconds).padStart(2, "0");
  if (hours > 0) {
    return `${hours}:${String(minutes).padStart(2, "0")}:${paddedSeconds}`;
  }
  return `${minutes}:${paddedSeconds}`;
}

function searchResultRatingValue(item) {
  const raw = firstSearchResultValue(item, ["rank", "rating", "score"]);
  const value = Number(String(raw).replace(",", "."));
  if (!Number.isFinite(value) || value <= 0) {
    return null;
  }
  return Math.max(0, Math.min(5, value));
}

function formatSearchRating(value) {
  if (!Number.isFinite(value)) {
    return "";
  }
  return Number(value.toFixed(1)).toString();
}

function searchResultRatingText(item) {
  const rating = searchResultRatingValue(item);
  return rating == null ? t("search.ratingNone") : t("search.ratingValue", { rating: formatSearchRating(rating) });
}

function createSearchResultRatingBadge(item) {
  const rating = searchResultRatingValue(item);
  if (rating == null) {
    return null;
  }
  const badge = document.createElement("span");
  badge.className = "search-result-rating-badge";
  badge.setAttribute("role", "img");
  badge.setAttribute("aria-label", searchResultRatingText(item));
  badge.title = searchResultRatingText(item);
  const value = document.createElement("span");
  value.textContent = `★ ${rating.toFixed(1)}`;
  badge.appendChild(value);
  return badge;
}

function searchResultStatusLabel(item) {
  const localSource = String(item?.local_source || "").trim();
  if (localSource === "favlist") {
    return t("search.favorited");
  }
  if (localSource === "follow") {
    return t("search.followed");
  }
  const source = String(item?.source || "").trim();
  if (source === "bilikara" || source === "cloudflare" || source === "sheets") {
    return "";
  }
  if (source === "favlist") {
    return t("search.favorited");
  }
  if (String(item?.mid || item?.fav_uid || "").trim()) {
    return t("search.followed");
  }
  return "";
}

function createSearchResultUrlLine(item) {
  const line = document.createElement("div");
  line.className = "search-result-url";

  const ownerName = searchResultOwnerName(item);
  if (ownerName) {
    const owner = document.createElement("span");
    owner.className = "search-result-owner owner-badge-label";
    renderOwnerBadgeLabel(owner, ownerName);
    line.appendChild(owner);
  }
  const rating = document.createElement("span");
  rating.className = "search-result-rating-text";
  rating.textContent = searchResultRatingText(item);
  line.appendChild(rating);

  return line;
}

function renderSearchResults(items) {
  renderSearchResultItems(elements.searchResults, items, t("search.empty"));
}

// A pending request owns its button; the cards follow once it settles.
function localizeLocalSearchResults() {
  if (window.BilikaraLocalVideos?.current) return window.BilikaraLocalVideos.current.localize();
  const container = elements.searchResults;
  if (localLibrarySearch.loading || container.classList.contains("hidden") || container.querySelector('button[aria-busy="true"]')) return;
  renderSearchResults(localLibrarySearch.failed ? [] : localLibrarySearch.data.items);
}

function renderSharedSearchResults(items) {
  renderSearchResultItems(elements.sharedSearchResults, items, t("search.sharedNoResults"));
}

function setSourcesFollowBrowseMessage(message, isError = false) {
  if (elements.sourcesFollowMessage) elements.sourcesFollowMessage.textContent = "";
  if (isError && message) setAppMessage(message, true);
}

function setFavlistBrowseMessage(message, isError = false) {
  if (elements.favlistBrowseMessage) elements.favlistBrowseMessage.textContent = elements.favlistBrowseMessage.dataset.sharingResult || "";
  if (isError && message) setAppMessage(message, true);
}

function setSourceManagementInlineMessage(target, message, isError = false) {
  if (target === "sources-favorites") {
    setFavlistBrowseMessage(message, isError);
    return;
  }
  setSourcesFollowBrowseMessage(message, isError);
}

function setSourceManagementMessage(target, message, isError = false) {
  setSourceManagementInlineMessage(target, "");
  setAppMessage(message, isError);
}

function setSourceManagementLoadingMessage(target, message) {
  setSourceManagementInlineMessage(target, message);
}

function appendSearchResultCoverFallback(cover, stateName) {
  const fallback = document.createElement("span");
  fallback.className = "search-result-cover-fallback";
  fallback.dataset.i18n = "search.thumbnailFallback";
  fallback.textContent = t("search.thumbnailFallback");
  cover.appendChild(fallback);
  cover.classList.add("is-empty");
  cover.classList.toggle("is-error", stateName === "error");
  cover.dataset.coverState = stateName;
}

function renderSearchResultCoverImage(cover, coverUrl, { eagerCover = false, prefetchedCover = null } = {}) {
  if (!coverUrl) {
    appendSearchResultCoverFallback(cover, "missing");
    return;
  }
  if (prefetchedCover?.complete) {
    if (prefetchedCover.naturalWidth) {
      cover.appendChild(prefetchedCover);
      cover.dataset.coverState = "loaded";
    } else {
      appendSearchResultCoverFallback(cover, "error");
    }
    return;
  }
  const image = prefetchedCover || document.createElement("img");
  if (!prefetchedCover) {
    image.alt = "";
    image.loading = eagerCover ? "eager" : "lazy";
    image.decoding = "async";
    image.referrerPolicy = "no-referrer";
  }
  cover.dataset.coverState = "loading";
  image.onload = () => {
    if (image.parentElement === cover) cover.dataset.coverState = "loaded";
  };
  image.onerror = () => {
    if (image.parentElement !== cover) return;
    image.remove();
    appendSearchResultCoverFallback(cover, "error");
  };
  cover.appendChild(image);
  if (!prefetchedCover) image.src = coverUrl;
}

function createSearchResultCover(item, { eagerCover = false } = {}) {
  const cover = document.createElement("div");
  cover.className = "search-result-cover";
  renderSearchResultCoverImage(cover, searchResultCoverUrl(item), { eagerCover });

  const stats = document.createElement("div");
  stats.className = "search-result-cover-stats";
  const playCount = window.BilikaraSongDetail.formatPlayCount(firstSearchResultValue(item, ["played_count", "play_count", "play", "view", "views"]));
  if (playCount) {
    const plays = document.createElement("span");
    plays.className = "search-result-plays";
    plays.setAttribute("role", "img");
    plays.setAttribute("aria-label", `${t("search.playCountLabel")} ${playCount}`);
    plays.title = plays.getAttribute("aria-label");
    plays.innerHTML = '<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="1.25" y="2.5" width="13.5" height="11" rx="2.5"/><path d="m6.5 5 4 3-4 3Z"/></svg>';
    const value = document.createElement("span");
    value.textContent = playCount;
    plays.appendChild(value);
    stats.appendChild(plays);
  }
  const ratingBadge = createSearchResultRatingBadge(item);
  if (ratingBadge) stats.appendChild(ratingBadge);
  const duration = formatSearchDuration(firstSearchResultValue(item, ["preserved_1", "duration", "length"]));
  if (duration) {
    const durationNode = document.createElement("span");
    durationNode.className = "search-result-duration";
    durationNode.textContent = duration;
    stats.appendChild(durationNode);
  }
  if (stats.children.length) cover.appendChild(stats);
  const statusLabel = searchResultStatusLabel(item);
  if (statusLabel) {
    const status = document.createElement("span");
    status.className = "search-result-follow";
    status.textContent = statusLabel;
    status.title = statusLabel;
    cover.appendChild(status);
  }
  return cover;
}

function createSearchResultRow(item, { eagerCover = false } = {}) {
  const row = document.createElement("article");
  row.className = "search-result-item";
  searchResultItemByElement.set(row, item);
  const itemUrl = String(item?.url || "").trim();
  if (itemUrl) {
    row.dataset.url = itemUrl;
  }

  const cover = createSearchResultCover(item, { eagerCover });

  const meta = document.createElement("div");
  meta.className = "search-result-meta search-result-body";
  const title = document.createElement("div");
  title.className = "search-result-title";
  title.textContent = String(item?.title || "");

  const url = createSearchResultUrlLine(item);

  const button = document.createElement("button");
  button.type = "button";
  button.className = "primary-button search-result-add";
  button.dataset.url = itemUrl;
  button.textContent = t("search.detail");

  meta.append(title, url);
  row.append(cover, meta, button);
  return row;
}

function remoteResultPaginationOptions(container, items, emptyText) {
  const owner = requestDetailOwnerForContainer(container);
  let data = {}, load = null, loading = false, key = owner, positionKey;
  if (owner === "uids" || owner === "favorites") {
    const favorites = owner === "favorites";
    data = (favorites ? state.favlistBrowseData : state.followBrowseData) || {};
    const selected = favorites ? state.favlistBrowseSelectedFolderId : state.followBrowseSelectedUid;
    const query = String(data.query || "");
    loading = favorites ? state.favlistBrowseLoading : state.followBrowseLoading;
    key = JSON.stringify([owner, selected, query, favorites ? state.favlistBrowseSeq : state.followBrowseSeq]);
    positionKey = JSON.stringify([owner, selected, query]);
    load = page => favorites
      ? fetchGatchaFavlistBrowse(selected, query, page)
      : fetchGatchaBrowse(selected, query, page);
  } else if (owner === "name" || owner === "artist") {
    const mode = d1BrowseModeState(owner);
    data = mode.data || {};
    loading = mode.loading;
    const query = { kind: owner, letter: mode.letter, tag: mode.tag, locale: mode.locale, query: mode.query };
    key = JSON.stringify([query, mode.seq]);
    if (typeof data.has_more === "boolean") load = page => fetchD1Browse({ ...query, ...page });
  } else if (owner === "categories") {
    const category = selectedCategoryBrowseDefinition();
    data = { matched_count: state.categoryBrowseMatchedCount, has_more: state.categoryBrowseHasMore };
    loading = state.categoryBrowseLoading;
    const query = { tags: category?.tags || [], query: state.categoryBrowseQuery };
    key = JSON.stringify([query, state.categoryBrowseSeq]);
    if (!state.categoryBrowseError) load = page => fetchD1CategoryBrowse({ ...query, ...page });
  } else if (owner === "shared" || owner === "local") {
    const search = owner === "shared" ? canonicalBilikaraSearch : localLibrarySearch;
    key = JSON.stringify([owner, search.seq]);
    data = search.data || {};
    loading = search.loading;
    // The shared query follows the draft; later pages belong to the submitted text.
    const query = owner === "shared" ? search.submitted : search.query;
    if (typeof data.has_more === "boolean") {
      load = page => owner === "shared" ? searchCatalog(query, page) : searchGatchaCache(query, page);
    }
  }
  const limited = !load;
  const total = !limited && Number.isSafeInteger(data.matched_count) && data.matched_count >= 0
    ? data.matched_count : (limited || data.has_more === false ? items.length : null);
  const readAhead = load ? 2 : 0;
  const readSize = ["shared", "local"].includes(owner) ? 72 : undefined;
  return { key, positionKey, items, total, hasMore: Boolean(data.has_more), limited, load, loading, readAhead, readSize,
    emptyText, language: state.language, prefetch: readAhead > 0 };
}

function renderSearchResultItems(container, items, emptyText = "") {
  if (!container) return;
  if (!window.BilikaraResultPager) {
    renderSearchResultPage(container, items, emptyText);
    return;
  }
  let pager = remoteResultPagers.get(container);
  if (!pager) {
    pager = window.BilikaraResultPager.create(container, {
      translate: t,
      retainPages:true,
      onCommit:(items, target) => {
        const owner = requestDetailOwnerForContainer(container);
        target.querySelectorAll(".search-result-item").forEach((row, index) => applyRequestResultSelection(row, items[index], owner));
        syncRemoteRequestPanelSizeTier();
      },
      renderItems: (page, message, target = container) => renderSearchResultPage(target, page, message, requestDetailOwnerForContainer(container)),
      reportError: message => setAppMessage(message, true),
    });
    remoteResultPagers.set(container, pager);
  }
  pager.update(remoteResultPaginationOptions(container, Array.isArray(items) ? items : [], emptyText));
}

const remoteGridSources = new WeakMap();
function renderRemoteGridPages(container, items, key, renderPage, {loading = false, emptyText = ""} = {}) {
  let source = remoteGridSources.get(container);
  const signature = JSON.stringify([key, items]);
  if (!source || source.signature !== signature) {
    source = {signature, items};
    remoteGridSources.set(container, source);
  }
  let pager = remoteResultPagers.get(container);
  if (!pager) {
    pager = window.BilikaraResultPager.create(container, {
      translate: t,
      renderItems: (page, message, target = container) => renderPage(target, page, message),
      reportError: message => setAppMessage(message, true),
    });
    remoteResultPagers.set(container, pager);
  }
  pager.update({key, items:source.items, total:items.length, pageSize:window.BilikaraResultPager.documentPageSize.compact, limited:true, hasMore:false,
    loading, emptyText, language:state.language});
}

function renderSourceCardPage(container, entries, emptyText, favorites = false) {
  container.replaceChildren();
  if (!entries.length) container.append(window.BilikaraBrowseSearch.empty(emptyText, t));
  for (const entry of entries) {
    const id = String(favorites ? entry.id : entry.uid);
    const title = favorites
      ? String(entry.title || (entry.placeholder ? `${t("favlist.folder")} ${entry.folder_id}` : id || t("favlist.folder")))
      : followOwnerDisplayName(entry);
    const button = document.createElement("button");
    button.type = "button";
    button.className = favorites ? "follow-up-button favlist-browse-button" : "follow-up-button";
    button.classList.toggle("source-card-placeholder", Boolean(entry.placeholder));
    button.dataset[favorites ? "folderId" : "uid"] = id;
    button.title = title;
    const name = document.createElement("span");
    name.className = "follow-up-name";
    name.textContent = title;
    const count = document.createElement("span");
    count.className = "follow-up-count";
    // A queued source has no count yet; its status label fills this line.
    count.textContent = entry.placeholder ? "" : t(favorites ? "favlist.mediaCount" : "follow.countSongs", {
      count:Number((favorites ? entry.media_count : entry.count) || entry.count || 0),
    });
    button.append(name, count);
    if (entry.avatar_url) {
      const avatar = document.createElement("img");
      avatar.className = "follow-up-avatar";
      avatar.alt = "";
      avatar.loading = "lazy";
      avatar.referrerPolicy = "no-referrer";
      avatar.src = entry.avatar_url;
      button.append(avatar);
    }
    window.BilikaraSourceStatus?.syncCard(button, state.data?.gatcha, t);
    container.append(button);
  }
}

function hideRemoteResultPager(container) {
  if (container) remoteResultPagers.get(container)?.hide();
}

function renderSearchResultPage(container, items, emptyText = "", owner = requestDetailOwnerForContainer(container)) {
  if (!container) {
    return;
  }
  const normalizedItems = Array.isArray(items) ? items : [];
  container.classList.remove("hidden");
  if (!normalizedItems.length) {
    container.replaceChildren(window.BilikaraBrowseSearch.empty(emptyText || t("search.empty"), t));
    syncRemoteRequestPanelSizeTier();
    return;
  }
  container.replaceChildren(...normalizedItems.map((item, index) => {
    const row = createSearchResultRow(item, {
      eagerCover: index < expandedSearchEagerCoverCount,
    });
    applyRequestResultSelection(row, item, owner);
    return row;
  }));
  syncRemoteRequestPanelSizeTier();
}

function appendSearchResultItems(container, items) {
  if (!container || !Array.isArray(items) || !items.length) {
    return;
  }
  const existingEmpty = container.querySelector(".search-empty");
  if (existingEmpty) {
    existingEmpty.remove();
  }
  container.classList.remove("hidden");
  items.forEach((item) => {
    const row = createSearchResultRow(item);
    applyRequestResultSelection(row, item, requestDetailOwnerForContainer(container));
    container.appendChild(row);
  });
  syncRemoteRequestPanelSizeTier();
}

const localLibrarySearch = {query:"", data:null, seq:0, loading:false};
const canonicalBilikaraSearch = {
  data: null,
  query: "",
  items: [],
  message: "",
  isError: false,
  hasSearched: false,
  seq: 0,
  loading: false,
};

function syncBilikaraSearchView() {
  const query = canonicalBilikaraSearch.query;
  const items = canonicalBilikaraSearch.items;
  const message = canonicalBilikaraSearch.message;
  const isError = canonicalBilikaraSearch.isError;
  const hasSearched = canonicalBilikaraSearch.hasSearched;
  const loading = canonicalBilikaraSearch.loading;

  if (elements.sharedSearchQuery && elements.sharedSearchQuery.value !== query) {
    elements.sharedSearchQuery.value = query;
  }
  window.BilikaraBrowseSearch?.primary(elements.searchForm, {translate:t});
  window.BilikaraBrowseSearch?.primary(elements.sharedSearchForm, {translate:t});

  setSharedSearchMessage(message, isError);

  if (elements.sharedSearchResults) {
    globalThis.BilikaraBrowseSearch?.wait(elements.sharedSearchResults, loading && !items.length);
    if (isError && !loading) {
      renderSearchResultItems(elements.sharedSearchResults, [], t("search.loadFailed"));
    } else if ((loading && !items.length) || (!hasSearched && !items.length && !message)) {
      elements.sharedSearchResults.innerHTML = "";
      elements.sharedSearchResults.classList.add("hidden");
      hideRemoteResultPager(elements.sharedSearchResults);
    } else {
      renderSharedSearchResults(items);
    }
  }
  syncRemoteRequestPanelSizeTier();
}

async function executeCanonicalBilikaraSearch(queryStr) {
  const query = String(queryStr || "").trim();
  if (canonicalBilikaraSearch.loading && canonicalBilikaraSearch.submitted === query) return;
  if (!query) {
    canonicalBilikaraSearch.query = "";
    canonicalBilikaraSearch.items = [];
    canonicalBilikaraSearch.message = "";
    canonicalBilikaraSearch.isError = false;
    canonicalBilikaraSearch.hasSearched = false;
    syncBilikaraSearchView();
    setAppMessage(t("search.keywordRequired"), true);
    return;
  }

  const searchSeq = canonicalBilikaraSearch.seq + 1;
  canonicalBilikaraSearch.seq = searchSeq;
  canonicalBilikaraSearch.query = query;
  canonicalBilikaraSearch.submitted = query;
  canonicalBilikaraSearch.loading = true;
  canonicalBilikaraSearch.message = t("search.sharedSearching");
  canonicalBilikaraSearch.isError = false;
  canonicalBilikaraSearch.hasSearched = true;
  syncBilikaraSearchView();

  if (elements.sharedSearchButton) {
    elements.sharedSearchButton.disabled = true;
    elements.sharedSearchButton.setAttribute("aria-busy", "true");
  }

  try {
    const data = await searchCatalog(query);
    const poolItems = data.items;
    if (canonicalBilikaraSearch.seq !== searchSeq) {
      return;
    }
    const seenBvids = new Set();
    const freshItems = poolItems.filter((item) => {
      const bvid = String(item?.bvid || "").trim();
      if (!bvid || seenBvids.has(bvid)) {
        return false;
      }
      seenBvids.add(bvid);
      return true;
    });

    canonicalBilikaraSearch.data = data;
    canonicalBilikaraSearch.items = freshItems;
    canonicalBilikaraSearch.message = freshItems.length ? "" : t("search.sharedNoResults");
    canonicalBilikaraSearch.isError = false;
  } catch (error) {
    if (canonicalBilikaraSearch.seq !== searchSeq) {
      return;
    }
    // A failed read is not an empty result: forget its pages and offer it again.
    canonicalBilikaraSearch.data = null;
    canonicalBilikaraSearch.items = [];
    canonicalBilikaraSearch.message = "";
    canonicalBilikaraSearch.isError = true;
    canonicalBilikaraSearch.hasSearched = false;
    setAppMessage(error.message || t("error.sharedSearchFailed"), true);
  } finally {
    if (canonicalBilikaraSearch.seq === searchSeq) {
      canonicalBilikaraSearch.loading = false;
      if (elements.sharedSearchButton) {
        elements.sharedSearchButton.disabled = false;
        elements.sharedSearchButton.removeAttribute("aria-busy");
      }
      syncBilikaraSearchView();
    }
  }
}

function d1BrowseModeState(kind = state.remoteDiscoverMode) {
  const normalizedKind = kind === "artist" ? "artist" : "name";
  if (!state.d1BrowseModes[normalizedKind]) state.d1BrowseModes[normalizedKind] = {
    letter: "",
    tag: "",
    locale: "",
    query: "",
    data: null,
    loading: false,
    seq: 0,
    error: "",
  };
  return state.d1BrowseModes[normalizedKind];
}

function d1BrowseTitle(kind = state.remoteDiscoverMode) {
  return kind === "artist" ? t("search.artistBrowse") : t("search.nameBrowse");
}

function d1BrowsePickLetterText(kind = state.remoteDiscoverMode) {
  return kind === "artist" ? t("search.browsePickArtistLetter") : t("search.browsePickLetter");
}

function d1BrowseSearchPlaceholder(kind = state.remoteDiscoverMode) {
  const mode = d1BrowseModeState(kind);
  return mode.tag
    ? t("search.browseItemPlaceholder")
    : t("search.tagBrowsePlaceholder", { title: d1BrowseTitle(kind) });
}

function d1BrowseItemKey(item) {
  return String(item?.bvid || item?.url || item?.id || `${item?.title || ""}\n${searchResultOwnerName(item)}`).trim();
}

function categoryBrowseIdForName(name) {
  return encodeURIComponent(String(name || "").trim()).replace(/%/g, "_");
}

function categoryBrowseDefinitions() {
  const groups = [];
  const byKey = new Map();
  (window.BilikaraCatalogCategories?.categories || []).forEach((definition) => {
    const key = String(definition?.key || "").trim();
    const tags = (Array.isArray(definition?.tags) ? definition.tags : []).map((value) => String(value || "").trim()).filter(Boolean);
    if (!key || !tags.length) {
      return;
    }
    let group = byKey.get(key);
    if (!group) {
      const imageIndex = groups.length;
      group = {
        id: categoryBrowseIdForName(key),
        key,
        name: t(`search.category.${key}`),
        coverUrl: categoryBrowseImageUrls[imageIndex] || "",
        tags: [],
      };
      byKey.set(key, group);
      groups.push(group);
    }
    tags.forEach((tag) => {
      if (!group.tags.includes(tag)) {
        group.tags.push(tag);
      }
    });
  });
  return groups;
}

function selectedCategoryBrowseDefinition() {
  const selectedId = String(state.categoryBrowseSelectedId || "");
  return categoryBrowseDefinitions().find((entry) => entry.id === selectedId) || null;
}

function mergeBrowseItems(existingItems, nextItems) {
  const seen = new Set();
  const items = [];
  [...(Array.isArray(existingItems) ? existingItems : []), ...(Array.isArray(nextItems) ? nextItems : [])].forEach((item) => {
    const key = d1BrowseItemKey(item);
    if (!key || seen.has(key)) {
      return;
    }
    seen.add(key);
    items.push(item);
  });
  return items;
}

function d1BrowsePanel(kind) {
  return kind === "artist"
    ? elements.remoteDiscoverArtistPanel
    : elements.remoteDiscoverNamePanel;
}

function ensureD1BrowseView(kind = state.remoteDiscoverMode) {
  const panel = d1BrowsePanel(kind);
  if (!panel) {
    return null;
  }
  let view = panel.querySelector("[data-d1-browse-view]");
  if (view) {
    return view;
  }
  view = document.createElement("div");
  view.className = "tag-browser";
  view.dataset.d1BrowseView = kind === "artist" ? "artist" : "name";
  view.innerHTML = `
    <form class="tag-browser-search" data-d1-browse-search>
      <input type="text" autocomplete="off" data-d1-browse-query>
      <button type="submit" class="primary-button" data-d1-browse-submit></button>
    </form>
    <div class="tag-browser-alphabet" data-d1-browse-alphabet></div>
    <div class="tag-browser-nav">
      <button type="button" class="secondary-button tag-browser-back hidden" data-d1-browse-back></button>
      <div class="tag-browser-current" data-d1-browse-current></div>
    </div>
    <div class="tag-browser-tags" data-d1-browse-tags></div>
    <div class="search-results hidden" data-d1-browse-results></div>
    <p class="gatcha-message tag-browser-message" data-d1-browse-message role="status"></p>
  `;
  panel.appendChild(view);
  return view;
}

const emptyD1Tags = [];
function renderD1TagPage(container, entries, emptyText = t("search.browseNoTags")) {
  container.replaceChildren();
  if (!entries.length) container.append(window.BilikaraBrowseSearch.empty(emptyText, t));
  for (const entry of entries) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "tag-browser-tag";
    button.dataset.tag = String(entry.tag || "");
    button.dataset.locale = String(entry.locale || "");
    const name = document.createElement("span");
    name.className = "tag-browser-tag-name";
    name.textContent = String(entry.tag || "");
    const count = document.createElement("span");
    count.className = "tag-browser-tag-count";
    count.textContent = t("search.browseTagCount", {count:Number(entry.count || 0)});
    button.append(name, count);
    container.append(button);
  }
}

function renderD1BrowseView(kind = state.remoteDiscoverMode) {
  const normalizedKind = kind === "artist" ? "artist" : "name";
  const mode = d1BrowseModeState(normalizedKind);
  const view = ensureD1BrowseView(normalizedKind);
  if (!view) {
    return;
  }
  const title = d1BrowseTitle(normalizedKind);
  const queryInput = view.querySelector("[data-d1-browse-query]");
  const submitButton = view.querySelector("[data-d1-browse-submit]");
  const alphabet = view.querySelector("[data-d1-browse-alphabet]");
  const backButton = view.querySelector("[data-d1-browse-back]");
  const current = view.querySelector("[data-d1-browse-current]");
  const tagGrid = view.querySelector("[data-d1-browse-tags]");
  const results = view.querySelector("[data-d1-browse-results]");
  const message = view.querySelector("[data-d1-browse-message]");

  if (queryInput && document.activeElement !== queryInput) {
    queryInput.value = mode.query || "";
  }
  if (queryInput) {
    queryInput.placeholder = d1BrowseSearchPlaceholder(normalizedKind);
  }
  if (submitButton) {
    submitButton.textContent = t("search.submit");
    submitButton.disabled = mode.loading;
    submitButton.toggleAttribute("aria-busy", mode.loading);
  }
  if (alphabet) {
    alphabet.classList.toggle("hidden", Boolean(mode.letter));
    window.BilikaraBrowseSearch.letters(alphabet, d1BrowseLetters, { active: mode.letter, disabled: mode.loading });
  }
  view.classList.toggle("has-letter", Boolean(mode.letter));
  view.classList.toggle("has-tag", Boolean(mode.tag));
  if (backButton) {
    backButton.textContent = t("common.back");
    backButton.classList.toggle("hidden", !mode.letter);
    backButton.disabled = false;
  }

  const tags = Array.isArray(mode.data?.tags) ? mode.data.tags : emptyD1Tags;
  const items = Array.isArray(mode.data?.items) ? mode.data.items : [];
  if (current) {
    // The tab above says whether these are names or artists.
    current.textContent = mode.letter ? [mode.letter, mode.tag].filter(Boolean).join(" / ") : "";
    current.closest(".tag-browser-nav")?.classList.toggle("hidden", !mode.letter);
  }
  if (tagGrid) {
    tagGrid.classList.toggle("hidden", Boolean(mode.tag));
    if (mode.tag || !mode.letter) {
      tagGrid.replaceChildren();
      hideRemoteResultPager(tagGrid);
      if (!mode.letter) {
        const hint = document.createElement("div");
        hint.className = "search-empty";
        hint.textContent = d1BrowsePickLetterText(normalizedKind);
        tagGrid.append(hint);
      }
    } else {
      let pager = remoteResultPagers.get(tagGrid);
      if (!pager) {
        pager = window.BilikaraResultPager.create(tagGrid, {
          translate: t,
          renderItems: (entries, message, target = tagGrid) => renderD1TagPage(target, entries, message),
          rows: 6,
          reportError: text => setAppMessage(text, true),
        });
        remoteResultPagers.set(tagGrid, pager);
      }
      pager.update({key: JSON.stringify([normalizedKind, mode.letter, mode.query, mode.seq]),
        positionKey: JSON.stringify([normalizedKind, mode.letter, mode.query]),
        items: tags, total: tags.length, limited: true, hasMore: false, loading: mode.loading,
        emptyText: t(mode.loading ? "search.browseLoading" : mode.error ? "search.loadFailed" : "search.browseNoTags"), language: state.language});
    }
  }
  if (results) {
    if (mode.tag) {
      const scrollTop = results.scrollTop;
      renderSearchResultItems(results, items, t(mode.loading ? "search.browseItemsLoading" : mode.error ? "search.loadFailed" : "search.sharedNoResults"));
      results.scrollTop = scrollTop;
    } else {
      results.innerHTML = "";
      results.classList.add("hidden");
      hideRemoteResultPager(results);
    }
  }
  if (message) message.textContent = "";
  window.BilikaraBrowseSearch?.sync(view.querySelector("[data-d1-browse-search]"),
    view.querySelector(".tag-browser-nav"), {
      key: JSON.stringify([normalizedKind, mode.letter, mode.tag, mode.locale]),
      title: mode.tag || [title, mode.letter].filter(Boolean).join(" / "),
      query: mode.query, loading: mode.loading, translate: t, available: Boolean(mode.letter),
    });
  syncRemoteRequestPanelSizeTier();
}

async function loadD1Browse({ kind = state.remoteDiscoverMode, letter = "", query = "", tag = "", locale = "", append = false } = {}) {
  const normalizedKind = kind === "artist" ? "artist" : "name";
  const mode = d1BrowseModeState(normalizedKind);
  if (append && (mode.loading || !mode.tag || !mode.data?.has_more)) return;
  const offset = append ? Number(mode.data.next_offset) : 0;
  const searchSeq = mode.seq + 1;
  mode.seq = searchSeq;
  if (!append) {
    mode.letter = String(letter || "").trim().toUpperCase();
    mode.query = String(query || "").trim();
    mode.tag = String(tag || "").trim();
    mode.locale = String(locale || "").trim();
    mode.data = null;
    if (!mode.tag) mode.tagList = null;
  }
  mode.loading = true;
  mode.error = "";
  renderD1BrowseView(normalizedKind);
  try {
    const data = await fetchD1Browse({
      kind: normalizedKind,
      letter: mode.letter,
      query: mode.query,
      tag: mode.tag,
      locale: mode.locale,
      limit: mode.tag ? d1BrowseItemLimit : d1BrowseTagLimit,
      offset,
    });
    if (mode.seq !== searchSeq) {
      return;
    }
    const items = mergeBrowseItems(append ? mode.data?.items : [], data?.items);
    mode.data = {...data, items};
    if (typeof data?.has_more === "boolean") {
      mode.data.has_more = data.has_more && Number.isSafeInteger(data.next_offset) && data.next_offset > offset && Boolean(data.items?.length);
    }
    if (!mode.tag) mode.tagList = { letter: mode.letter, query: mode.query, data: mode.data };
  } catch (error) {
    if (mode.seq === searchSeq) {
      mode.error = error.message;
      setAppMessage(error.message, true);
    }
  } finally {
    if (mode.seq === searchSeq) {
      mode.loading = false;
      renderD1BrowseView(normalizedKind);
    }
  }
}

function ensureCategoryBrowseView() {
  if (!elements.remoteDiscoverCategoriesPanel) {
    return null;
  }
  let view = elements.remoteDiscoverCategoriesPanel.querySelector("[data-category-browse-view]");
  if (view) {
    return view;
  }
  view = document.createElement("div");
  view.className = "category-browser";
  view.dataset.categoryBrowseView = "1";
  view.innerHTML = `
    <div class="category-browser-home" data-category-browser-home>
      <div class="category-browser-grid" data-category-browser-grid></div>
    </div>
    <div class="category-browser-detail hidden" data-category-browser-detail>
      <form class="tag-browser-search category-browser-search" data-category-browse-search>
        <input type="text" autocomplete="off" data-category-browse-query>
        <button type="submit" class="primary-button" data-category-browse-submit></button>
      </form>
      <div class="category-browser-nav" data-category-browser-nav>
        <button type="button" class="secondary-button tag-browser-back" data-category-browse-back></button>
        <div class="category-browser-tabs" data-category-browser-tabs></div>
      </div>
      <div class="search-results category-browser-results" data-category-browse-results></div>
      <p class="gatcha-message tag-browser-message" data-category-browse-message role="status"></p>
    </div>
  `;
  elements.remoteDiscoverCategoriesPanel.appendChild(view);
  return view;
}

function createCategoryBrowseCard(category, { compact = false } = {}) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = compact ? "category-browser-tab" : "category-browser-card";
  button.dataset.categoryId = category.id;
  const media = document.createElement("span");
  media.className = compact ? "category-browser-tab-media" : "category-browser-card-media";
  if (category.coverUrl) {
    const image = document.createElement("img");
    image.src = category.coverUrl;
    image.alt = "";
    image.loading = "lazy";
    image.decoding = "async";
    media.appendChild(image);
  }
  const name = document.createElement("span");
  name.className = compact ? "category-browser-tab-name" : "category-browser-card-name";
  name.textContent = category.name;
  button.append(media, name);
  return button;
}

function renderCategoryBrowseView() {
  const view = ensureCategoryBrowseView();
  if (!view) {
    return;
  }
  const categories = categoryBrowseDefinitions();
  const selected = selectedCategoryBrowseDefinition();
  const home = view.querySelector("[data-category-browser-home]");
  const detail = view.querySelector("[data-category-browser-detail]");
  const grid = view.querySelector("[data-category-browser-grid]");
  // Back sits beside the strip, so revealing the selected cover never scrolls it away.
  const nav = view.querySelector("[data-category-browser-nav]");
  const backButton = nav?.querySelector("[data-category-browse-back]");
  const tabs = view.querySelector("[data-category-browser-tabs]");
  const queryInput = view.querySelector("[data-category-browse-query]");
  const submitButton = view.querySelector("[data-category-browse-submit]");
  const results = view.querySelector("[data-category-browse-results]");
  const message = view.querySelector("[data-category-browse-message]");

  home?.classList.toggle("hidden", Boolean(selected));
  detail?.classList.toggle("hidden", !selected);
  if (grid && !selected) {
    renderRemoteGridPages(grid, categories, `categories:${state.language}`, (target, entries) => {
      target.replaceChildren(...entries.map(category => createCategoryBrowseCard(category)));
    });
  }
  if (!selected) {
    hideRemoteResultPager(results);
    window.BilikaraCatalogCategories?.revealStrip(tabs, null);
    window.BilikaraBrowseSearch?.reset(view.querySelector("[data-category-browse-search]"));
    syncRemoteRequestPanelSizeTier();
    return;
  }
  if (backButton && backButton.textContent !== t("common.back")) {
    backButton.textContent = t("common.back");
  }
  if (queryInput && document.activeElement !== queryInput) {
    queryInput.value = state.categoryBrowseQuery || "";
  }
  if (queryInput) {
    queryInput.placeholder = t("search.browseItemPlaceholder");
  }
  if (submitButton) {
    submitButton.textContent = t("search.submit");
    submitButton.disabled = state.categoryBrowseLoading;
    submitButton.toggleAttribute("aria-busy", state.categoryBrowseLoading);
  }
  if (tabs) {
    window.BilikaraCatalogCategories?.holdStrip(tabs);
    tabs.innerHTML = "";
    categories.forEach((category) => {
      const tab = createCategoryBrowseCard(category, { compact: true });
      tab.classList.toggle("active", category.id === selected.id);
      tab.disabled = state.categoryBrowseLoading && category.id === selected.id;
      tabs.appendChild(tab);
    });
  }
  if (results) {
    renderSearchResultItems(results, state.categoryBrowseItems,
      t(state.categoryBrowseLoading ? "search.browseItemsLoading"
        : state.categoryBrowseError || "search.sharedNoResults"));
  }
  if (message) message.textContent = "";
  window.BilikaraBrowseSearch?.sync(view.querySelector("[data-category-browse-search]"), nav, {
    key: selected.id, title: selected.name, query: state.categoryBrowseQuery,
    loading: state.categoryBrowseLoading, translate: t, limitQuery: window.BilikaraBrowseSearch.categoryQuery,
  });
  // After the search bar has wrapped the strip, so the strip has its final width.
  window.BilikaraCatalogCategories?.revealStrip(tabs, selected.id);
  syncRemoteRequestPanelSizeTier();
}

async function loadCategoryBrowse({ categoryId = state.categoryBrowseSelectedId, query = state.categoryBrowseQuery, append = false } = {}) {
  const category = categoryBrowseDefinitions().find((entry) => entry.id === categoryId);
  if (!category) {
    state.categoryBrowseSelectedId = "";
    state.categoryBrowseItems = [];
    state.categoryBrowseOffset = 0;
    state.categoryBrowseHasMore = false;
    renderCategoryBrowseView();
    return;
  }
  const searchSeq = state.categoryBrowseSeq + 1;
  state.categoryBrowseSeq = searchSeq;
  state.categoryBrowseSelectedId = category.id;
  state.categoryBrowseQuery = window.BilikaraBrowseSearch.categoryQuery(query);
  state.categoryBrowseError = "";
  if (!append) {
    state.categoryBrowseItems = [];
    state.categoryBrowseOffset = 0;
    state.categoryBrowseHasMore = false;
    state.categoryBrowseMatchedCount = null;
  }
  state.categoryBrowseLoading = true;
  renderCategoryBrowseView();
  try {
    const data = await fetchD1CategoryBrowse({
      tags: category.tags,
      query: state.categoryBrowseQuery,
      offset: append ? state.categoryBrowseOffset : 0,
      limit: d1BrowseItemLimit,
    });
    if (state.categoryBrowseSeq !== searchSeq) {
      return;
    }
    const nextItems = Array.isArray(data.items) ? data.items : [];
    state.categoryBrowseItems = append ? mergeBrowseItems(state.categoryBrowseItems, nextItems) : mergeBrowseItems([], nextItems);
    state.categoryBrowseHasMore = Boolean(data.has_more);
    state.categoryBrowseMatchedCount = Number.isSafeInteger(data.matched_count) ? data.matched_count : null;
    state.categoryBrowseOffset = Number(data.next_offset ?? (append ? state.categoryBrowseOffset + nextItems.length : nextItems.length)) || state.categoryBrowseItems.length;
  } catch (error) {
    if (state.categoryBrowseSeq === searchSeq) {
      state.categoryBrowseError = error.categoryErrorKey || "search.loadFailed";
      if (error.categoryErrorKey) state.categoryBrowseHasMore = false;
      setAppMessage(error.message, true);
    }
  } finally {
    if (state.categoryBrowseSeq === searchSeq) {
      state.categoryBrowseLoading = false;
      renderCategoryBrowseView();
    }
  }
}

function paginatedBrowseStatus(items, { loading, loadingText, emptyText = "" }) {
  if (loading) {
    return items.length ? t("follow.loadingMore") : loadingText;
  }
  return items.length ? "" : emptyText;
}

function selectedFavlistFolder() {
  const folders = Array.isArray(state.favlistBrowseData?.folders) ? state.favlistBrowseData.folders : [];
  return window.BilikaraSourceStatus.selectedFolder(state.data?.gatcha, folders, state.favlistBrowseSelectedFolderId);
}

function renderFavlistBrowse() {
  if (!elements.favlistGrid || !elements.favlistSongResults) {
    return;
  }
  const folders = Array.isArray(state.favlistBrowseData?.folders) ? state.favlistBrowseData.folders : [];
  elements.sourcesFavlistPullForm?.classList.toggle("hidden", Boolean(state.favlistBrowseSelectedFolderId));
  const items = Array.isArray(state.favlistBrowseData?.items) ? state.favlistBrowseData.items : [];
  const hasMore = Boolean(state.favlistBrowseData?.has_more);
  const placeholders = window.BilikaraSourceStatus?.queuedSources?.(state.data?.gatcha, "favorites",
    folders.map(folder => folder?.folder_id || folder?.id)) || [];
  const signature = JSON.stringify({
    loading: state.favlistBrowseLoading,
    error: state.favlistBrowseError,
    selected: state.favlistBrowseSelectedFolderId,
    sourceState: window.BilikaraSourceStatus.sourceState(state.data?.gatcha, {folderId: state.favlistBrowseSelectedFolderId}),
    folders,
    placeholders,
    items,
    hasMore,
    language: state.language,
  });
  if (signature === state.favlistBrowseRenderSignature) {
    return;
  }
  state.favlistBrowseRenderSignature = signature;

  const hasSelectedFolder = Boolean(state.favlistBrowseSelectedFolderId);
  elements.favlistListView?.classList.toggle("hidden", hasSelectedFolder);
  elements.favlistItemsView?.classList.toggle("hidden", !hasSelectedFolder);
  if (elements.favlistSearchQuery) {
    elements.favlistSearchQuery.disabled = state.favlistBrowseLoading;
  }
  if (elements.favlistSearchButton) {
    elements.favlistSearchButton.disabled = state.favlistBrowseLoading;
    elements.favlistSearchButton.toggleAttribute("aria-busy", state.favlistBrowseLoading);
  }

  if (!hasSelectedFolder) {
    hideRemoteResultPager(elements.favlistSongResults);
    window.BilikaraBrowseSearch?.reset(elements.favlistSearchForm);
    if (elements.favlistSearchButton) {
      elements.favlistSearchButton.disabled = state.favlistBrowseLoading;
      elements.favlistSearchButton.toggleAttribute("aria-busy", state.favlistBrowseLoading);
    }
    renderRemoteGridPages(elements.favlistGrid, [...placeholders, ...folders], "favorites", (target, entries, message) =>
      renderSourceCardPage(target, entries, message, true), {
        loading:state.favlistBrowseLoading,
        emptyText:t(state.favlistBrowseLoading ? "favlist.loadingFolders" : state.favlistBrowseError ? "search.loadFailed" : "favlist.noBrowseFolders"),
      });
    setFavlistBrowseMessage(state.favlistBrowseLoading ? t("favlist.loadingFolders") : "");
    syncRemoteRequestPanelSizeTier();
    return;
  }

  const folder = selectedFavlistFolder();
  if (elements.favlistBrowseAvatar) {
    const avatarUrl = String(folder?.avatar_url || "").trim();
    elements.favlistBrowseAvatar.classList.toggle("hidden", !avatarUrl);
    if (avatarUrl) {
      elements.favlistBrowseAvatar.src = avatarUrl;
    } else {
      elements.favlistBrowseAvatar.removeAttribute("src");
    }
  }
  if (elements.favlistBrowseTitle) {
    elements.favlistBrowseTitle.textContent = String(folder?.title || state.favlistBrowseSelectedFolderId || t("favlist.folder"));
  }
  if (elements.favlistBrowseCount) {
    const matchedCount = Number(state.favlistBrowseData?.matched_count);
    const totalCount = Number.isFinite(matchedCount)
      ? matchedCount
      : Number(folder?.media_count || folder?.count || items.length || 0);
    elements.favlistBrowseCount.textContent = t("follow.itemCount", { shown: items.length, total: totalCount });
  }
  if (elements.favlistSearchButton) {
    elements.favlistSearchButton.disabled = state.favlistBrowseLoading;
    elements.favlistSearchButton.toggleAttribute("aria-busy", state.favlistBrowseLoading);
  }
  renderSearchResultItems(
    elements.favlistSongResults,
    items,
    state.favlistBrowseLoading ? t("favlist.loadingItems") : state.favlistBrowseError ? t("search.loadFailed") : window.BilikaraSourceStatus.emptyText(state.data?.gatcha, {folderId: state.favlistBrowseSelectedFolderId}, t, t("favlist.noItems")),
  );
  setFavlistBrowseMessage(paginatedBrowseStatus(items, {
    loading: state.favlistBrowseLoading,
    hasMore,
    loadingText: t("favlist.loadingItems"),
  }));
  window.BilikaraBrowseSearch?.sync(elements.favlistSearchForm,
    elements.favlistItemsView.querySelector(".follow-browser-head"), {
      key: state.favlistBrowseSelectedFolderId, title: elements.favlistBrowseTitle.textContent,
      query: String(state.favlistBrowseData?.selected_folder_id || "") === state.favlistBrowseSelectedFolderId
        ? state.favlistBrowseData.query : "",
      loading: state.favlistBrowseLoading, translate: t,
    });
  syncRemoteRequestPanelSizeTier();
}

async function loadFavlistBrowse({
  folderId = state.favlistBrowseSelectedFolderId,
  query = "",
  keepQuery = false,
  append = false,
} = {}) {
  if (state.favlistBrowseLoading) {
    return;
  }
  const seq = state.favlistBrowseSeq + 1;
  state.favlistBrowseSeq = seq;
  state.favlistBrowseLoading = true;
  state.favlistBrowseError = "";
  state.favlistBrowseSelectedFolderId = String(folderId || "").trim();
  state.favlistBrowseData = window.BilikaraSourceStatus.dataFor(state.favlistBrowseData, "selected_folder_id", state.favlistBrowseSelectedFolderId);
  renderFavlistBrowse();
  try {
    const offset = append ? Number(state.favlistBrowseData?.next_offset || 0) : 0;
    const nextData = await fetchGatchaFavlistBrowse(
      state.favlistBrowseSelectedFolderId,
      query,
      { offset, limit: browsePageSize },
    );
    if (state.favlistBrowseSeq !== seq) {
      return;
    }
    const previousItems = append && Array.isArray(state.favlistBrowseData?.items)
      ? state.favlistBrowseData.items
      : [];
    state.favlistBrowseData = {
      ...nextData,
      items: mergeBrowseItems(previousItems, nextData.items),
    };
    state.favlistBrowseSelectedFolderId = window.BilikaraSourceStatus.selectedFolderId(
      state.data?.gatcha, nextData.selected_folder_id, state.favlistBrowseSelectedFolderId);
    if (!keepQuery && elements.favlistSearchQuery) {
      elements.favlistSearchQuery.value = String(nextData.query || "");
    }
  } catch (error) {
    if (state.favlistBrowseSeq === seq) {
      state.favlistBrowseError = error.message;
      setAppMessage(error.message, true);
    }
  } finally {
    if (state.favlistBrowseSeq === seq) {
      state.favlistBrowseLoading = false;
      renderFavlistBrowse();
      window.BilikaraSourceStatus?.flush("favorites");
    }
  }
}

function requestResultItemKey(item) {
  return String(
    item?.bvid
      || item?.url
      || item?.id
      || `${item?.title || ""}\n${searchResultOwnerName(item)}`,
  ).trim();
}

function requestDetailOwnerForContainer(container) {
  if (!container) {
    return "";
  }
  if (container === elements.sharedSearchResults || container.closest?.("#remote-search-shared-panel")) {
    return "shared";
  }
  if (container === elements.searchResults || container.closest?.("#remote-search-local-panel")) {
    return "local";
  }
  if (container === elements.sourcesFollowResults || container.closest?.("#remote-sources-uids-panel")) {
    return "uids";
  }
  if (container === elements.favlistSongResults || container.closest?.("#remote-sources-favorites-panel")) {
    return "favorites";
  }
  if (container.closest?.("#remote-discover-categories-panel")) {
    return "categories";
  }
  if (container.closest?.("#remote-discover-name-panel")) {
    return "name";
  }
  if (container.closest?.("#remote-discover-artist-panel")) {
    return "artist";
  }
  return "";
}

function requestDetailContainerForOwner(owner) {
  const containers = {
    shared: elements.sharedSearchResults,
    local: elements.searchResults,
    categories: elements.remoteDiscoverCategoriesPanel?.querySelector?.("[data-category-browse-results]"),
    name: elements.remoteDiscoverNamePanel?.querySelector?.("[data-d1-browse-results]"),
    artist: elements.remoteDiscoverArtistPanel?.querySelector?.("[data-d1-browse-results]"),
    uids: elements.sourcesFollowResults,
    favorites: elements.favlistSongResults,
  };
  return containers[owner] || null;
}

function requestDetailSafeControl(owner) {
  let buttons = [];
  let datasetKey = "";
  let value = owner;
  if (["shared", "local"].includes(owner)) {
    buttons = Array.from(elements.remoteSearchModeButtons || []);
    datasetKey = "remoteSearchMode";
  } else if (["categories", "name", "artist"].includes(owner)) {
    buttons = Array.from(elements.remoteDiscoverModeButtons || []);
    datasetKey = "remoteDiscoverMode";
  } else if (["uids", "favorites"].includes(owner)) {
    buttons = Array.from(elements.remoteSourcesModeButtons || []);
    datasetKey = "remoteSourcesMode";
  }
  const secondary = buttons.find((button) => button.dataset?.[datasetKey] === value);
  if (secondary?.isConnected && !secondary.closest?.("[inert]")) {
    return secondary;
  }
  const topView = ["shared", "local"].includes(owner)
    ? "search"
    : ["categories", "name", "artist"].includes(owner)
      ? "discover"
      : "sources";
  return Array.from(elements.remoteRequestViewButtons || [])
    .find((button) => button.dataset.remoteRequestView === topView) || null;
}

function applyRequestResultSelection(row, item, owner) {
  if (!row || !owner) {
    return;
  }
  const itemKey = requestResultItemKey(item);
  row.dataset.requestResultOwner = owner;
  row.dataset.requestResultKey = itemKey;
  const selected = state.requestDetailSelections[owner];
  const isSelected = Boolean(itemKey && selected?.selectedKey === itemKey);
  row.classList.toggle("is-selected", isSelected);
  row.setAttribute("aria-current", isSelected ? "true" : "false");
}

function resolveRequestDetailReturnFocus(previouslyFocused, item) {
  const owner = String(item?.detailOwner || "");
  const selectedKey = String(item?.detailSelectedKey || "");
  if (
    previouslyFocused?.isConnected
    && !previouslyFocused.closest?.("[inert]")
  ) {
    return previouslyFocused;
  }
  const container = requestDetailContainerForOwner(owner);
  const recoveredRow = Array.from(container?.querySelectorAll?.(".search-result-item") || [])
    .find((row) => row.dataset.requestResultKey === selectedKey);
  if (recoveredRow?.isConnected && !recoveredRow.closest?.("[inert]")) {
    recoveredRow.tabIndex = -1;
    return recoveredRow;
  }
  if (container?.isConnected && !container.closest?.("[inert]")) {
    container.tabIndex = -1;
    return container;
  }
  return requestDetailSafeControl(owner);
}

function openSearchResultDetail(event, container, source = "") {
  if (!searchDetailController || !container || event.target.closest("button[data-url]")) {
    return false;
  }
  const card = event.target.closest(".search-result-item[data-url]");
  if (!card || !container.contains(card)) {
    return false;
  }
  const item = searchResultItemByElement.get(card);
  const owner = requestDetailOwnerForContainer(container) || source;
  if (!item || !owner || !state.requestDetailSelections[owner]) {
    return false;
  }
  const selectedKey = requestResultItemKey(item);
  state.requestDetailSelections[owner] = { selectedKey, focusElement: card };
  state.activeRequestDetailOwner = owner;
  Array.from(container.querySelectorAll?.(".search-result-item") || []).forEach((row) => {
    const selected = row === card;
    row.classList.toggle("is-selected", selected);
    row.setAttribute("aria-current", selected ? "true" : "false");
  });
  const avatarUrl = window.BilikaraSongDetail.ownerAvatarFromCachedOwners(
    item,
    state.followBrowseData?.owners,
  );
  event.preventDefault();
  card.tabIndex = -1;
  card.focus({ preventScroll: true });
  searchDetailController.open({
    ...item,
    avatar_url: avatarUrl,
    detailSource: source || owner,
    detailOwner: owner,
    detailSelectedKey: selectedKey,
  });
  return true;
}

function initSearchDetailController() {
  if (searchDetailController || !window.BilikaraSongDetail) {
    return;
  }
  searchDetailController = window.BilikaraSongDetail.createSongDetailController({
    container: elements.remoteShell,
    t,
    requestButtonClass: "primary-button",
    nextButtonClass: "secondary-button",
    resolveReturnFocus: resolveRequestDetailReturnFocus,
    modal: { id: "songDetail", register: registerRemoteModal, opened: remoteModalOpened, closed: remoteModalClosed },
    onClose: () => {
      state.activeRequestDetailOwner = "";
    },
    onRequest: (url, position, item) => addByUrl(
      url,
      position,
      String(item?.detailSource || item?.detailOwner || "search"),
    ),
  });
}

function selectedFollowOwner() {
  const owners = Array.isArray(state.followBrowseData?.owners) ? state.followBrowseData.owners : [];
  return owners.find((owner) => String(owner.uid || "") === state.followBrowseSelectedUid) || null;
}

function ownerNameFromStateByUid(uid) {
  const normalizedUid = String(uid || "").trim();
  if (!normalizedUid || !state.data) {
    return "";
  }
  const entries = [
    state.data.current_item,
    ...(Array.isArray(state.data.playlist) ? state.data.playlist : []),
    ...(Array.isArray(state.data.history) ? state.data.history : []),
  ];
  for (const entry of entries) {
    if (String(entry?.owner_mid || "").trim() !== normalizedUid) {
      continue;
    }
    const ownerName = String(entry?.owner_name || "").trim();
    if (ownerName) {
      return ownerName;
    }
  }
  return "";
}

function followOwnerDisplayName(owner) {
  const uid = String(owner?.uid || "").trim();
  const ownerName = String(owner?.name || "").trim();
  const stateOwnerName = ownerNameFromStateByUid(uid);
  if (ownerName && ownerName !== `UID ${uid}`) {
    return ownerName;
  }
  return stateOwnerName || ownerName || `UID ${uid}`;
}

function scheduleFavlistBrowseReloadFromState(previousSnapshot, nextSnapshot) {
  const previousUpdatedAt = Number(previousSnapshot?.gatcha_favlist_updated_at || 0);
  const nextUpdatedAt = Number(nextSnapshot?.gatcha_favlist_updated_at || 0);
  if (!state.favlistBrowseData || !nextUpdatedAt || nextUpdatedAt <= previousUpdatedAt) {
    return;
  }
  window.BilikaraSourceStatus?.queueReload("favorites", () => !state.favlistBrowseLoading, () => {
    state.favlistBrowseRenderSignature = "";
    loadFavlistBrowse({
      folderId: state.favlistBrowseSelectedFolderId,
      query: String(elements.favlistSearchQuery?.value || "").trim(),
      keepQuery: true,
    });
  });
}

function renderSourcesFollowBrowse() {
  if (!elements.sourcesFollowGrid || !elements.sourcesFollowResults) {
    return;
  }

  const owners = Array.isArray(state.followBrowseData?.owners) ? state.followBrowseData.owners : [];
  elements.sourcesFollowUidForm?.classList.toggle("hidden", Boolean(state.followBrowseSelectedUid));
  const items = Array.isArray(state.followBrowseData?.items) ? state.followBrowseData.items : [];
  const hasMore = Boolean(state.followBrowseData?.has_more);
  const placeholders = window.BilikaraSourceStatus?.queuedSources?.(state.data?.gatcha, "uids",
    owners.map(owner => owner?.uid)) || [];
  const taskBusy = gatchaTaskBusy();
  const sourceBusy = gatchaSourceBusy();
  const signature = JSON.stringify({
    loading: state.followBrowseLoading,
    error: state.followBrowseError,
    selected: state.followBrowseSelectedUid,
    sourceState: window.BilikaraSourceStatus.sourceState(state.data?.gatcha, {uid: state.followBrowseSelectedUid}),
    owners,
    placeholders,
    items,
    hasMore,
    uidSaving: state.gatchaUidSaving,
    taskBusy,
    sourceBusy,
    language: state.language,
  });
  if (signature === state.sourcesFollowBrowseRenderSignature) {
    return;
  }
  state.sourcesFollowBrowseRenderSignature = signature;

  const hasSelectedUid = Boolean(state.followBrowseSelectedUid);
  elements.sourcesFollowListView?.classList.toggle("hidden", hasSelectedUid);
  elements.sourcesFollowItemsView?.classList.toggle("hidden", !hasSelectedUid);
  if (elements.sourcesFollowUidInput) {
    elements.sourcesFollowUidInput.disabled = state.gatchaUidSaving || sourceBusy;
  }
  if (elements.sourcesAddFollowUidButton) {
    elements.sourcesAddFollowUidButton.disabled = state.gatchaUidSaving || sourceBusy;
    window.BilikaraSourceStatus.setBusy(elements.sourcesAddFollowUidButton, state.gatchaUidSaving || sourceBusy);
    window.BilikaraExportGuard.writeLabel(elements.sourcesAddFollowUidButton, sourceBusy ? t("gatcha.pulling") : state.gatchaUidSaving ? t("search.adding") : t("gatcha.add"));
  }
  if (elements.sourcesFollowSearchQuery) {
    elements.sourcesFollowSearchQuery.disabled = state.followBrowseLoading;
  }
  if (elements.sourcesFollowSearchButton) {
    elements.sourcesFollowSearchButton.disabled = state.followBrowseLoading;
    elements.sourcesFollowSearchButton.toggleAttribute("aria-busy", state.followBrowseLoading);
  }

  if (!hasSelectedUid) {
    hideRemoteResultPager(elements.sourcesFollowResults);
    window.BilikaraBrowseSearch?.reset(elements.sourcesFollowSearchForm);
    renderRemoteGridPages(elements.sourcesFollowGrid, [...placeholders, ...owners], "uids", renderSourceCardPage, {
      loading:state.followBrowseLoading,
      emptyText:t(state.followBrowseLoading ? "follow.loadingOwners" : state.followBrowseError ? "search.loadFailed" : "follow.noOwners"),
    });
    setSourcesFollowBrowseMessage(state.followBrowseLoading ? t("follow.loadingOwners") : "");
    syncRemoteRequestPanelSizeTier();
    return;
  }

  const owner = selectedFollowOwner();
  if (elements.sourcesFollowAvatar) {
    const avatarUrl = String(owner?.avatar_url || "").trim();
    elements.sourcesFollowAvatar.classList.toggle("hidden", !avatarUrl);
    if (avatarUrl) {
      elements.sourcesFollowAvatar.src = avatarUrl;
    } else {
      elements.sourcesFollowAvatar.removeAttribute("src");
    }
  }
  if (elements.sourcesFollowTitle) {
    elements.sourcesFollowTitle.textContent = followOwnerDisplayName(owner) || `UID ${state.followBrowseSelectedUid}`;
  }
  if (elements.sourcesFollowCount) {
    const matchedCount = Number(state.followBrowseData?.matched_count);
    const totalCount = Number.isFinite(matchedCount)
      ? matchedCount
      : Number(owner?.count || items.length || 0);
    elements.sourcesFollowCount.textContent = t("follow.itemCount", { shown: items.length, total: totalCount });
  }
  renderSearchResultItems(
    elements.sourcesFollowResults,
    items,
    state.followBrowseLoading ? t("follow.loadingItems") : state.followBrowseError ? t("search.loadFailed") : window.BilikaraSourceStatus.emptyText(state.data?.gatcha, {uid: state.followBrowseSelectedUid}, t, t("follow.noItems")),
  );
  setSourcesFollowBrowseMessage(paginatedBrowseStatus(items, {
    loading: state.followBrowseLoading,
    hasMore,
    loadingText: t("follow.loadingItems"),
  }));
  window.BilikaraBrowseSearch?.sync(elements.sourcesFollowSearchForm,
    elements.sourcesFollowItemsView.querySelector(".follow-browser-head"), {
      key: state.followBrowseSelectedUid, title: elements.sourcesFollowTitle.textContent,
      query: String(state.followBrowseData?.selected_uid || "") === state.followBrowseSelectedUid
        ? state.followBrowseData.query : "",
      loading: state.followBrowseLoading, translate: t,
    });
  syncRemoteRequestPanelSizeTier();
}

async function loadFollowBrowse({
  uid = state.followBrowseSelectedUid,
  query = "",
  keepQuery = false,
  append = false,
} = {}) {
  if (state.followBrowseLoading) {
    return;
  }
  const seq = state.followBrowseSeq + 1;
  state.followBrowseSeq = seq;
  state.followBrowseLoading = true;
  state.followBrowseError = "";
  state.followBrowseSelectedUid = String(uid || "").trim();
  state.followBrowseData = window.BilikaraSourceStatus.dataFor(state.followBrowseData, "selected_uid", state.followBrowseSelectedUid);
  renderSourcesFollowBrowse();
  try {
    const offset = append ? Number(state.followBrowseData?.next_offset || 0) : 0;
    const nextData = await fetchGatchaBrowse(
      state.followBrowseSelectedUid,
      query,
      { offset, limit: browsePageSize },
    );
    if (state.followBrowseSeq !== seq) {
      return;
    }
    const previousItems = append && Array.isArray(state.followBrowseData?.items)
      ? state.followBrowseData.items
      : [];
    state.followBrowseData = {
      ...nextData,
      items: mergeBrowseItems(previousItems, nextData.items),
    };
    state.followBrowseSelectedUid = String(nextData.selected_uid ?? state.followBrowseSelectedUid ?? "");
    if (!keepQuery && elements.sourcesFollowSearchQuery) {
      elements.sourcesFollowSearchQuery.value = String(nextData.query || "");
    }
  } catch (error) {
    if (state.followBrowseSeq === seq) {
      state.followBrowseError = error.message;
      setAppMessage(error.message, true);
    }
  } finally {
    if (state.followBrowseSeq === seq) {
      state.followBrowseLoading = false;
      renderSourcesFollowBrowse();
      window.BilikaraSourceStatus?.flush("uids");
    }
  }
}

async function refreshFollowBrowseAfterGatchaUidAdd(uid = "") {
  state.sourcesFollowBrowseRenderSignature = "";
  const currentUid = String(state.followBrowseSelectedUid || "").trim();
  // Keep the owner list visible after a pull, like the Host: an owner that is
  // already followed would open with the songs from before the pull.
  void uid;
  await loadFollowBrowse({ uid: currentUid, query: "", keepQuery: false });
}

async function addGatchaUidFromInput(input, { messageTarget = "sources-follow" } = {}) {
  const uid = String(input?.value || "").trim();
  if (!uid) {
    setSourceManagementMessage(messageTarget, t("gatcha.uidRequired"), true);
    return;
  }
  if (state.gatchaUidSaving) {
    return;
  }
  if (gatchaSourceBusy()) {
    setSourceManagementMessage(messageTarget, gatchaTaskBusyMessage(), true);
    renderSourceManagementControls();
    return;
  }

  state.gatchaUidSaving = true;
  renderSourceManagementControls();
  setSourceManagementLoadingMessage(messageTarget, t("gatcha.checkingUid"));
  try {
    const preview = await previewGatchaUid(uid);
    const ownerName = preview?.name || `UID ${preview?.uid || uid}`;
    const confirmKey = preview?.cache_mode === "incremental" ? "gatcha.confirmPullLatest" : "gatcha.confirmPullAll";
    const followedPrefix = preview?.already_followed ? t("gatcha.alreadyFollowedPrefix") : "";
    setSourceManagementMessage(messageTarget, t("gatcha.detectedOwner", { prefix: followedPrefix, owner: ownerName }));

    if (!await confirmRemoteAction({
      title: "sources.addUid",
      message: t(confirmKey, { owner: ownerName }),
      action: "gatcha.confirmPullAction",
    })) {
      setSourceManagementMessage(messageTarget, t("remote.uidAddCancelled"));
      return;
    }

    const normalizedUid = preview?.uid || uid;
    if (gatchaSourceBusy()) {
      setSourceManagementMessage(messageTarget, gatchaTaskBusyMessage(), true);
      renderSourceManagementControls();
      return;
    }
    setSourceManagementLoadingMessage(messageTarget, t("gatcha.pullingOwnerItems", { name: ownerName }));
    window.BilikaraSourceStatus?.rememberSource({ uid: normalizedUid, title: preview?.name });
    const result = await addGatchaUid(normalizedUid);
    setSourceManagementMessage(messageTarget, gatchaUidResultMessage(result, normalizedUid));
    if (input) {
      input.value = "";
    }
    await refreshFollowBrowseAfterGatchaUidAdd(result?.uid || normalizedUid);
  } catch (error) {
    setSourceManagementMessage(messageTarget, error.message, true);
  } finally {
    state.gatchaUidSaving = false;
    renderSourceManagementControls();
  }
}

async function previewGatchaFavlistFromInput(input, { messageTarget = "sources-favorites" } = {}) {
  const uid = String(input?.value || "").trim();
  if (!uid) {
    setSourceManagementMessage(messageTarget, t("gatcha.uidRequired"), true);
    return;
  }
  if (gatchaSourceBusy()) {
    setSourceManagementMessage(messageTarget, gatchaTaskBusyMessage(), true);
    renderSourceManagementControls();
    return;
  }
  state.gatchaFavlistSaving = true;
  renderSourceManagementControls();
  setSourceManagementLoadingMessage(messageTarget, t("gatcha.readingFavlists"));
  try {
    const result = await previewGatchaFavlist(uid);
    if (openGatchaFavlistSheet(result?.uid || uid, result, { messageTarget })) {
      setSourceManagementMessage(messageTarget, t("gatcha.chooseFavlists"));
    }
  } catch (error) {
    setSourceManagementMessage(messageTarget, error.message, true);
  } finally {
    state.gatchaFavlistSaving = false;
    renderSourceManagementControls();
  }
}

// The shared pixel dice is presentation only; without it, draws complete as before.
let gatchaDiceController;
let gatchaCoverCandidate;
function gatchaDice() {
  if (gatchaDiceController === undefined) {
    gatchaDiceController = window.BilikaraGatchaDice?.create?.(document.getElementById("gatcha-dice")) || null;
  }
  return gatchaDiceController;
}

async function handleGatchaDraw(event = null) {
  // Accepting the shown song clears the candidate, so no new draw starts meanwhile.
  if (state.gatchaDrawBusy || state.gatchaRequestBusy || !gatchaLoggedIn()) return;
  const control = event?.currentTarget === elements.gatchaRetryButton ? elements.gatchaRetryButton : elements.gatchaButton;
  // Keyboard activation moves focus to the next action once the result is in.
  const keyboardFocus = event?.detail === 0 && document.activeElement === control;
  let drawn = false;
  state.gatchaDrawBusy = true;
  // The busy button and the rolling die already show progress (AGENTS 5.7).
  renderGatchaView();
  const request = (async () => {
    const response = await fetch("/api/gatcha/candidate", { headers: clientHeaders() });
    const payload = await response.json();
    if (!response.ok || !payload.ok) {
      throw new Error(localizedApiMessage(payload.error) || t("gatcha.drawFailed"));
    }
    window.BilikaraGatchaDice?.prefetchCover?.(payload.data, searchResultCoverUrl(payload.data));
    return payload;
  })();
  const dice = gatchaDice();
  try {
    // One complete throw plays even for a fast response; a slow one loops.
    if (dice) await dice.play(request, { onSlow: () => setGatchaMessage(t("gatcha.drawSlow")) });
    const payload = await request;

    state.gatchaCandidate = payload.data;
    elements.gatchaCandidateTitle.textContent = state.gatchaCandidate.title;
    drawn = true;
    renderGatchaView();
    setGatchaMessage(window.BilikaraCatalogCategories?.shrinkMessage?.(payload.data, t)
      ?? (payload.data.catalog_stale ? t("gatcha.catalogStale") : ""));
  } catch (error) {
    setGatchaMessage(error.message, true);
  } finally {
    state.gatchaDrawBusy = false;
    renderGatchaView();
    if (drawn) dice?.reveal(elements.gatchaResultView?.querySelector(".gatcha-result-copy"));
    const next = drawn ? elements.gatchaConfirmButton
      : (state.gatchaCandidate ? elements.gatchaRetryButton : elements.gatchaButton);
    // Only take focus back if the user has not moved it elsewhere meanwhile.
    const active = document.activeElement;
    const focusIsLocal = !active || active === document.body || Boolean(control.closest(".gatcha-panel")?.contains(active));
    if (keyboardFocus && focusIsLocal && next && !next.disabled) next.focus({ preventScroll: true });
  }
}

function setGatchaMessage(message, isError = false) {
  setAppMessage(message, isError);
}

// Accepting the candidate returns to the idle view and clears a failure dim.
function clearGatchaCandidate() {
  state.gatchaCandidate = null;
  renderGatchaView();
  gatchaDice()?.reset();
}

function setGatchaUidMessage(message, isError = false) {
  if (elements.gatchaUidMessage) {
    elements.gatchaUidMessage.textContent = "";
    elements.gatchaUidMessage.classList.remove("is-error");
    elements.gatchaUidMessage.classList.add("hidden");
  }
  setAppMessage(message, isError);
}

function setGatchaUidLoadingMessage(message) {
  if (!elements.gatchaUidMessage) {
    return;
  }
  elements.gatchaUidMessage.textContent = message || "";
  elements.gatchaUidMessage.classList.remove("is-error");
  elements.gatchaUidMessage.classList.toggle("hidden", !message);
}

function syncGatchaMainContent(hasCandidate) {
  elements.gatchaInitView?.classList.toggle("hidden", hasCandidate);
  elements.gatchaResultView?.classList.toggle("hidden", !hasCandidate);
}

function gatchaLoggedIn() {
  return Boolean(state.data?.bbdown?.login?.logged_in || state.data?.bbdown?.logged_in);
}

function renderGatchaCover(candidate) {
  const cover = elements.gatchaCandidateCover;
  if (!cover || candidate === gatchaCoverCandidate) return;
  gatchaCoverCandidate = candidate;
  cover.textContent = "";
  cover.classList.remove("is-empty", "is-error");
  delete cover.dataset.coverState;
  if (!candidate) return;
  const url = searchResultCoverUrl(candidate);
  const prefetchedCover = window.BilikaraGatchaDice?.takeCoverPrefetch?.(candidate, url);
  renderSearchResultCoverImage(cover, url, { eagerCover: true, prefetchedCover });
}

function renderGatchaView() {
  const loggedIn = gatchaLoggedIn();
  const notice = document.getElementById("gatcha-login-notice");
  // Before the first snapshot nobody knows whether the Host is signed in.
  if (notice) notice.hidden = loggedIn || !state.data;
  const hasCandidate = Boolean(state.gatchaCandidate);
  if (elements.gatchaCandidateTitle && state.gatchaCandidate?.title) {
    elements.gatchaCandidateTitle.textContent = state.gatchaCandidate.title;
  }
  renderGatchaCover(state.gatchaCandidate);
  syncGatchaMainContent(hasCandidate);
  gatchaDice()?.setResult(hasCandidate && !state.gatchaDrawBusy);
  // A redraw keeps the previous candidate visible; it cannot be confirmed
  // until the new draw settles (AGENTS 5.2). Its own submission keeps aria-busy.
  if (elements.gatchaConfirmButton && !elements.gatchaConfirmButton.hasAttribute("aria-busy")) {
    elements.gatchaConfirmButton.disabled = Boolean(state.gatchaDrawBusy);
    writeLabel(elements.gatchaConfirmButton, t("gatcha.confirm"));
  }
  if (elements.gatchaButton) {
    elements.gatchaButton.disabled = !loggedIn || state.gatchaDrawBusy;
    if (state.gatchaDrawBusy) elements.gatchaButton.setAttribute("aria-busy", "true");
    else elements.gatchaButton.removeAttribute("aria-busy");
    writeLabel(elements.gatchaButton, t(state.gatchaDrawBusy ? "gatcha.drawing" : "gatcha.title"));
  }
  if (elements.gatchaRetryButton) {
    elements.gatchaRetryButton.disabled = !loggedIn || state.gatchaDrawBusy || state.gatchaRequestBusy;
    if (state.gatchaDrawBusy) elements.gatchaRetryButton.setAttribute("aria-busy", "true");
    else elements.gatchaRetryButton.removeAttribute("aria-busy");
    writeLabel(elements.gatchaRetryButton, t(state.gatchaDrawBusy ? "gatcha.drawing" : "gatcha.retry"));
  }
}

function renderSourceManagementControls() {
  syncGatchaTaskTerminalMessage();
  window.BilikaraSourceStatus?.sync([document.getElementById("remote-sources-uids-panel"), document.getElementById("remote-sources-favorites-panel")], {
    task:state.data?.gatcha, loading:state.gatchaUidSaving || state.gatchaFavlistSaving || state.gatchaRefreshSaving, translate:t,
  });
  const taskBusy = gatchaTaskBusy();
  const sourceBusy = gatchaSourceBusy();
  if (elements.refreshGatchaCacheButton) {
    elements.refreshGatchaCacheButton.disabled = state.gatchaRefreshSaving || taskBusy;
    window.BilikaraSourceStatus.setBusy(elements.refreshGatchaCacheButton, state.gatchaRefreshSaving || taskBusy);
    writeLabel(elements.refreshGatchaCacheButton, t(taskBusy ? "gatcha.pulling" : state.gatchaRefreshSaving ? "gatcha.refreshing" : "gatcha.refresh"));
  }
  if (elements.sourcesFavlistUidInput) {
    elements.sourcesFavlistUidInput.disabled = state.gatchaFavlistSaving || sourceBusy;
  }
  if (elements.sourcesPullFavlistButton) {
    elements.sourcesPullFavlistButton.disabled = state.gatchaFavlistSaving || sourceBusy;
    window.BilikaraSourceStatus.setBusy(elements.sourcesPullFavlistButton, state.gatchaFavlistSaving || sourceBusy);
    writeLabel(elements.sourcesPullFavlistButton, t((taskBusy && sourceBusy) || state.gatchaFavlistSaving ? "gatcha.pulling" : "gatcha.pullFavlist"));
  }
  renderSourcesFollowBrowse();
}

// Remote ear-monitor UI / R1 integration contract:
// mount(root, {getSnapshot, t, onChange, deviceId, transportMode, getEventSource})
// returns {update, setEnabled, setLeadMs, selectTrack, resume, heartbeat,
// setConnected, destroy, getState}. R1 owns audio, preferences and SSE listeners;
// getEventSource follows replacements without opening another connection.
// onChange publishes {enabled, leadMs, selectedTrackId, tracks, status, keyShift, selectionFallback, backgroundBlocked}.
// setEnabled/resume are invoked synchronously in the click stack to unlock audio.
// deviceId is a local preference identity, never a page client ID or auth token.
const remoteEarMonitorRoot = document.getElementById("remote-ear-monitor");
let remoteEarMonitorController = null;
let remoteEarMonitorBound = false;
let remoteEarMonitorBusy = null;
let remoteEarMonitorActionFailed = false;
let remoteEarMonitorTracksSignature = "";
let remoteEarMonitorModel = {
  enabled: false, leadMs: 200, selectedTrackId: "", tracks: [], status: "off", keyShift: 0, selectionFallback: false, backgroundBlocked: false,
};
let remoteEarMonitorPreferenceDeviceId = "";
const remoteEarMonitorIdentityKey = "bilikara.remote.ear-monitor-device.v1";
const remoteEarMonitorPreferencePrefix = "bilikara.ear-monitor.v1.";
const remoteEarMonitorCleanupScanLimit = 128;
const remoteEarMonitorCleanupDeleteLimit = 32;

function remoteEarMonitorDeviceId() {
  if (window.BilikaraRemoteTransport?.mode !== "local") return "";
  if (remoteEarMonitorPreferenceDeviceId) return remoteEarMonitorPreferenceDeviceId;
  // LAN device credentials are HttpOnly; the readable identity is user/session
  // scoped, not device scoped. Public Remote peer IDs are document scoped too.
  // This one origin-local ID survives refresh, rename and room/session changes.
  try {
    const storage = window.localStorage;
    let record;
    try { record = JSON.parse(storage.getItem(remoteEarMonitorIdentityKey) || "null"); } catch { /* Create a new local preference identity. */ }
    remoteEarMonitorPreferenceDeviceId = typeof record?.id === "string" && record.id.length > 0 && record.id.length <= 128
      ? record.id : createClientId();
    record = { id: remoteEarMonitorPreferenceDeviceId, cursor: Number.isSafeInteger(record?.cursor) ? record.cursor : -1 };
    // Never remove old settings unless their replacement identity is durable.
    storage.setItem(remoteEarMonitorIdentityKey, JSON.stringify(record));
    const currentKey = remoteEarMonitorPreferencePrefix + encodeURIComponent(record.id);
    const length = storage.length;
    const start = record.cursor >= 0 ? Math.min(record.cursor, length - 1) : length - 1;
    const scanned = Math.min(start + 1, remoteEarMonitorCleanupScanLimit);
    const oldKeys = [];
    const candidates = [];
    for (let count = 0; count < scanned; count++) {
      const key = storage.key(start - count);
      if (!key?.startsWith(remoteEarMonitorPreferencePrefix) || key === currentKey) continue;
      oldKeys.push(key);
      const raw = storage.getItem(key);
      try {
        const value = raw?.length <= 2048 ? JSON.parse(raw) : null;
        if (value && typeof value.enabled === "boolean" && Number.isFinite(value.leadMs)
          && typeof value.selectedTrackId === "string") candidates.push(raw);
      } catch { /* Malformed legacy preferences are only cleanup candidates. */ }
    }
    // Legacy keys carry no recency metadata. Copy a sole unambiguous record,
    // without interpreting its policy; R1 validates settings when it mounts.
    if (storage.getItem(currentKey) === null && start === length - 1 && scanned === length && candidates.length === 1) {
      storage.setItem(currentKey, candidates[0]);
    }
    for (const key of oldKeys.slice(0, remoteEarMonitorCleanupDeleteLimit)) storage.removeItem(key);
    // Scan backwards, retaining progress for the next page load. Deleting the
    // inspected higher indices leaves the next lower index unchanged.
    record.cursor = start - scanned;
    storage.setItem(remoteEarMonitorIdentityKey, JSON.stringify(record));
  } catch {
    // Storage denial/quota must not prevent listening. Refresh persistence is
    // unavailable then; retain a single ephemeral identity for this document.
  }
  if (!remoteEarMonitorPreferenceDeviceId) remoteEarMonitorPreferenceDeviceId = createClientId();
  return remoteEarMonitorPreferenceDeviceId;
}

function remoteEarMonitorAvailable() {
  return window.BilikaraRemoteTransport?.mode === "local"
    && state.data?.capabilities?.ear_monitor === true;
}

function setRemoteEarMonitorConnected(connected) {
  remoteEarMonitorController?.setConnected(connected);
  // Reconnection may deliver the same revision on a new EventSource. Let R1
  // follow that source even when the snapshot revision guard rejects a replay.
  if (connected && state.data) remoteEarMonitorController?.update(state.data);
}

function syncRemoteEarMonitor(snapshot) {
  if (!remoteEarMonitorRoot) return;
  remoteEarMonitorRoot.hidden = !remoteEarMonitorAvailable();
  if (!remoteEarMonitorController && remoteEarMonitorAvailable()) {
    remoteEarMonitorController = window.BilikaraEarMonitor?.mount(remoteEarMonitorRoot, {
      getSnapshot: () => state.data,
      t,
      onChange(model) {
        remoteEarMonitorModel = model;
        renderRemoteEarMonitor();
      },
      deviceId: remoteEarMonitorDeviceId(),
      transportMode: window.BilikaraRemoteTransport?.mode,
      getEventSource: () => state.eventSource,
    });
    if (remoteEarMonitorController) {
      bindRemoteEarMonitor();
      setRemoteEarMonitorConnected(state.remoteConnectionPhase === "connected");
    }
  }
  // Also pass capability removal to an already mounted engine so it stops audio.
  remoteEarMonitorController?.update(snapshot);
  renderRemoteEarMonitor();
}

function renderRemoteEarMonitor() {
  const root = remoteEarMonitorRoot;
  if (!root || root.hidden) return;
  const model = remoteEarMonitorModel;
  const busy = remoteEarMonitorBusy;
  const toggle = root.querySelector("#ear-monitor-toggle");
  const resume = root.querySelector("#ear-monitor-resume");
  const lead = root.querySelector("#ear-monitor-lead");
  const select = root.querySelector("#ear-monitor-track");
  const setText = (node, value) => {
    if (node.textContent !== value) node.textContent = value;
  };
  toggle.checked = Boolean(model.enabled);
  toggle.disabled = !remoteEarMonitorController || Boolean(busy && !(busy.starting && model.enabled));
  const settings = root.querySelector("#ear-monitor-settings");
  // Keep the device's values and nodes resident while the monitor is off.
  // If the model turns off during editing, leave focus on the visible entry.
  if (!model.enabled && settings.contains(document.activeElement) && !toggle.disabled) toggle.focus();
  settings.hidden = !model.enabled;
  resume.hidden = model.status !== "resume_required";
  resume.disabled = Boolean(busy) || !remoteEarMonitorController;
  resume.dataset.i18n = resume.hasAttribute("aria-busy") ? "earMonitor.resuming" : "earMonitor.resume";
  setText(resume, t(resume.dataset.i18n));
  lead.disabled = Boolean(busy) || !remoteEarMonitorController;
  if (document.activeElement !== lead || busy) lead.value = String(model.leadMs);
  root.querySelectorAll("[data-ear-lead-step]").forEach((button) => {
    const delta = Number(button.dataset.earLeadStep);
    button.disabled = Boolean(busy) || !remoteEarMonitorController
      || Number(model.leadMs) + delta < -5000 || Number(model.leadMs) + delta > 5000;
  });

  const tracks = Array.isArray(model.tracks) ? model.tracks : [];
  const signature = JSON.stringify([state.language, tracks]);
  if (signature !== remoteEarMonitorTracksSignature) {
    remoteEarMonitorTracksSignature = signature;
    const options = tracks.map((track) => {
      const option = document.createElement("option");
      option.value = track.id;
      option.textContent = track.label || t("earMonitor.track");
      return option;
    });
    if (!options.length) {
      const option = document.createElement("option");
      option.value = "";
      option.textContent = t("earMonitor.noTracks");
      options.push(option);
    }
    select.replaceChildren(...options);
  }
  select.value = model.selectedTrackId || "";
  select.disabled = Boolean(busy) || !remoteEarMonitorController || !tracks.length;
  const statusKeys = {
    off: "earMonitor.off", aligned: "earMonitor.aligned", aligning: "earMonitor.aligning",
    resume_required: "earMonitor.resumeRequired", preparing: "earMonitor.preparing",
    no_tracks: "earMonitor.noTracks", output_unavailable: "earMonitor.outputUnavailable",
    disconnected: "earMonitor.disconnected", unavailable: "earMonitor.unavailable",
  };
  setText(root.querySelector("#ear-monitor-status"), t(
    remoteEarMonitorController ? statusKeys[model.status] || "earMonitor.unavailable" : "earMonitor.unavailable",
  ));
  const selectedTrack = tracks.find((track) => track.id === model.selectedTrackId);
  const fallback = root.querySelector("#ear-monitor-fallback");
  fallback.hidden = !model.enabled || selectedTrack?.delivery !== "original_fallback";
  setText(fallback, t("earMonitor.fallback"));
  const selectionFallback = root.querySelector("#ear-monitor-selection-fallback");
  selectionFallback.hidden = !model.enabled || !model.selectionFallback || !selectedTrack;
  setText(selectionFallback, t("earMonitor.selectionFallback", { track: selectedTrack?.label || t("earMonitor.track") }));
  const backgroundNotice = root.querySelector("#ear-monitor-background-blocked");
  backgroundNotice.hidden = !model.enabled || !model.backgroundBlocked;
  setText(backgroundNotice, t("earMonitor.backgroundBlocked"));
  const keyShift = Number(model.keyShift);
  const keyShiftNotice = root.querySelector("#ear-monitor-key-shift");
  keyShiftNotice.hidden = !model.enabled || !Number.isFinite(keyShift) || keyShift === 0;
  setText(keyShiftNotice, t("earMonitor.keyShift", { key: keyShift > 0 ? `+${keyShift}` : keyShift }));
  root.querySelector("#ear-monitor-notices").hidden = [fallback, selectionFallback, backgroundNotice, keyShiftNotice]
    .every(notice => notice.hidden);
  root.querySelector("#ear-monitor-error").hidden = !remoteEarMonitorActionFailed;
}

async function runRemoteEarMonitorAction(button, operation, { starting = false, stopping = false } = {}) {
  const previous = remoteEarMonitorBusy;
  // Off alone may supersede an accepted activation. The engine invalidates
  // that generation synchronously, before a late play() can publish state.
  if (previous && !(stopping && previous.starting)) return;
  if (button.disabled || !remoteEarMonitorAvailable()) return;
  previous?.button.removeAttribute("aria-busy");
  const action = { button, starting };
  remoteEarMonitorBusy = action;
  remoteEarMonitorActionFailed = false;
  button.setAttribute("aria-busy", "true");
  try {
    // Keep play() in the gesture stack and render the accepted state before waiting.
    const result = operation();
    renderRemoteEarMonitor();
    await result;
  } catch {
    if (remoteEarMonitorBusy === action) remoteEarMonitorActionFailed = true;
  } finally {
    if (remoteEarMonitorBusy === action) {
      remoteEarMonitorBusy = null;
      button.removeAttribute("aria-busy");
      renderRemoteEarMonitor();
    }
  }
}

function bindRemoteEarMonitor() {
  if (remoteEarMonitorBound) return;
  remoteEarMonitorBound = true;
  const root = remoteEarMonitorRoot;
  const toggle = root.querySelector("#ear-monitor-toggle");
  toggle.addEventListener("change", () => {
    const requested = toggle.checked;
    toggle.checked = Boolean(remoteEarMonitorModel.enabled);
    runRemoteEarMonitorAction(toggle, () => remoteEarMonitorController.setEnabled(requested), { starting: requested, stopping: !requested });
  });
  const resume = root.querySelector("#ear-monitor-resume");
  resume.addEventListener("click", () => runRemoteEarMonitorAction(resume, () => remoteEarMonitorController.resume(), { starting: true }));
  const select = root.querySelector("#ear-monitor-track");
  select.addEventListener("change", () => {
    const id = select.value;
    runRemoteEarMonitorAction(select, () => remoteEarMonitorController.selectTrack(id));
  });
  const lead = root.querySelector("#ear-monitor-lead");
  const changeLead = (button, value) => {
    if (!Number.isFinite(value)) {
      lead.value = String(remoteEarMonitorModel.leadMs);
      return;
    }
    const ms = Math.max(-5000, Math.min(5000, Math.round(value)));
    runRemoteEarMonitorAction(button, () => remoteEarMonitorController.setLeadMs(ms));
  };
  lead.addEventListener("change", () => changeLead(lead, lead.value.trim() ? Number(lead.value) : NaN));
  root.querySelectorAll("[data-ear-lead-step]").forEach((button) => {
    button.addEventListener("click", () => changeLead(button, Number(remoteEarMonitorModel.leadMs) + Number(button.dataset.earLeadStep)));
  });
}

function render() {
  const data = state.data;
  if (!data) {
    return;
  }
  // Requester tones follow members in the order they joined this session.
  window.BilikaraMediaList?.setMembers(data.session_user_entries);
  const playbackMode = frontendPlaybackMode(data.playback_mode);

  state.localPreparation?.sync();
  renderRemoteEarMonitor();
  window.BilikaraMediaOutput?.sync(data,{host:false,t,request:apiPost,bindHelp:bindRemoteContextualInfo,onError:message=>setFormMessage(message,true),accept:snapshot=>{if(applyStateSnapshot(snapshot))render();}});
  window.BilikaraCastRecovery?.sync();
  window.BilikaraKtvRemote?.room(data.ktv_room, data.media_output);
  renderRemoteIdentity();
  renderCurrentItem(data.current_item, playbackMode);
  renderCurrentRatingButton(data.current_item);
  renderAudioVariantBar(data.current_item, playbackMode);
  renderPlayerControls(data.current_item, playbackMode);
  renderRemoteAvSyncControls(playbackMode, data.player_settings);
  renderRemoteVolumeControls(playbackMode, data.player_settings);
  renderRemoteKeyShiftControls(playbackMode, data.player_settings);
  renderRemoteAccess(data.remote_access);
  renderSourcesFollowBrowse();
  renderListHeader(data.playlist || [], data.history || []);
  renderQueue(Array.isArray(data.playlist) ? data.playlist : []);
  renderHistory(Array.isArray(data.history) ? data.history : []);
  if (elements.historyExportDialog?.open) syncHistoryExportPreview();
  syncListView();
  syncRemoteRequestViewSelection();
  renderGatchaView();
  renderSourceManagementControls();
  syncPlaybackMetadataFieldVisibility();
  schedulePlaybackSheetAdaptiveLayout();
}

function frontendPlaybackMode(_mode) {
  return "local";
}

function playbackMetadataEntries() {
  const nodes = {
    title: elements.currentTitle,
    requester: elements.currentRequester,
    owner: elements.currentOwner,
  };
  const labelKeys = {
    title: "remote.showFullTitle",
    requester: "remote.showFullRequester",
    owner: "remote.showFullOwner",
  };
  return elements.playbackMetadataFields
    .map((wrapper) => {
      const key = wrapper.dataset.playbackMetadataField || "";
      return {
        key,
        wrapper,
        element: nodes[key] || null,
        labelKey: labelKeys[key] || "remote.showFullMetadata",
      };
    })
    .filter(({ element, wrapper }) => (
      element
      && wrapper
      && !wrapper.classList.contains("hidden")
      && !element.classList.contains("hidden")
      && Boolean(element.textContent?.trim())
    ));
}

function syncPlaybackMetadataFieldVisibility() {
  const nodes = {
    title: elements.currentTitle,
    requester: elements.currentRequester,
    owner: elements.currentOwner,
  };
  elements.playbackMetadataFields.forEach((wrapper) => {
    const element = nodes[wrapper.dataset.playbackMetadataField || ""];
    const visible = Boolean(
      element
      && !element.classList.contains("hidden")
      && !(wrapper.dataset.playbackMetadataField === "owner" && state.data?.current_item?.cache_status !== "ready")
      && element.textContent?.trim(),
    );
    wrapper.classList.toggle("hidden", !visible);
    if (!visible) {
      wrapper.classList.remove("is-clamped", "is-disclosable", "is-marquee");
      wrapper.style.removeProperty("--playback-metadata-lines");
      wrapper.removeAttribute("role");
      wrapper.removeAttribute("tabindex");
      wrapper.removeAttribute("aria-controls");
      wrapper.removeAttribute("aria-expanded");
      wrapper.removeAttribute("aria-label");
      delete wrapper.dataset.naturalLines;
      delete wrapper.dataset.visibleLines;
      delete wrapper.dataset.truncated;
    }
  });
}

function clearPlaybackMetadataPopoverPosition() {
  const popover = elements.playbackMetadataPopover;
  if (!popover) {
    return;
  }
  for (const property of [
    "width",
    "max-width",
    "max-height",
    "left",
    "right",
    "top",
    "bottom",
    "--remote-tooltip-arrow-left",
    "--remote-tooltip-transform-origin",
  ]) {
    popover.style.removeProperty(property);
  }
  delete popover.dataset.tooltipDirection;
  elements.playbackMetadataPopoverText?.style.removeProperty("max-height");
}

function closePlaybackMetadataPopover({ restoreFocus = false } = {}) {
  const popover = elements.playbackMetadataPopover;
  const anchor = state.playbackMetadataPopoverAnchor;
  const wasOpen = Boolean(state.playbackMetadataPopoverField);
  state.playbackMetadataPopoverField = "";
  elements.playbackMetadataFields.forEach((wrapper) => {
    if (wrapper.classList.contains("is-disclosable")) {
      wrapper.setAttribute("aria-expanded", "false");
    }
  });
  if (popover) {
    popover.classList.add("is-closing");
    popover.classList.remove("is-visible");
    popover.setAttribute("aria-hidden", "true");
    const closing = popover.__bilikaraCloseSequence = (popover.__bilikaraCloseSequence || 0) + 1;
    Promise.allSettled((popover.getAnimations?.() || []).map(animation => animation.finished)).then(() => {
      if (popover.__bilikaraCloseSequence !== closing || state.playbackMetadataPopoverField) return;
      if (typeof popover.hidePopover === "function" && popover.matches(":popover-open")) popover.hidePopover();
      popover.hidden = true;
      popover.classList.remove("is-closing");
      state.playbackMetadataPopoverAnchor = null;
      clearPlaybackMetadataPopoverPosition();
    });
  }
  if (
    restoreFocus
    && anchor?.isConnected
    && anchor.classList.contains("is-disclosable")
  ) {
    anchor.focus({ preventScroll: true });
  }
  return wasOpen;
}

function positionPlaybackMetadataPopover() {
  const popover = elements.playbackMetadataPopover;
  const anchor = state.playbackMetadataPopoverAnchor;
  const panel = elements.playbackSheetPanel;
  if (!popover || popover.hidden || !state.playbackMetadataPopoverField || !anchor || !panel) {
    return false;
  }

  const viewport = window.visualViewport;
  const viewportLeft = Number(viewport?.offsetLeft || 0);
  const viewportTop = Number(viewport?.offsetTop || 0);
  const viewportRight = viewportLeft + Number(viewport?.width || window.innerWidth);
  const viewportBottom = viewportTop + Number(viewport?.height || window.innerHeight);
  const panelRect = panel.getBoundingClientRect();
  const anchorRect = anchor.getBoundingClientRect();
  const inset = 8;
  const gap = 7;
  const boundaryLeft = Math.max(viewportLeft + inset, panelRect.left + inset);
  const boundaryRight = Math.min(viewportRight - inset, panelRect.right - inset);
  const boundaryTop = Math.max(viewportTop + inset, panelRect.top + inset);
  const boundaryBottom = Math.min(viewportBottom - inset, panelRect.bottom - inset);
  const widthLimit = Math.max(0, Math.min(320, boundaryRight - boundaryLeft));
  const heightLimit = Math.max(44, Math.min(224, boundaryBottom - boundaryTop));

  popover.style.width = "max-content";
  popover.style.maxWidth = String(Math.round(widthLimit)) + "px";
  popover.style.maxHeight = String(Math.round(heightLimit)) + "px";
  popover.style.left = "0px";
  popover.style.right = "auto";
  popover.style.top = "0px";
  popover.style.bottom = "auto";
  const style = getComputedStyle(popover);
  const verticalInset = playbackCssPixels(style.paddingTop) + playbackCssPixels(style.paddingBottom)
    + playbackCssPixels(style.borderTopWidth) + playbackCssPixels(style.borderBottomWidth);
  elements.playbackMetadataPopoverText.style.maxHeight = `${Math.max(0, heightLimit - verticalInset)}px`;

  const width = Math.min(popover.offsetWidth, widthLimit);
  const height = Math.min(popover.offsetHeight, heightLimit);
  const anchorCenter = anchorRect.left + (anchorRect.width / 2);
  const left = Math.max(
    boundaryLeft,
    Math.min(anchorCenter - (width / 2), boundaryRight - width),
  );
  const spaceAbove = anchorRect.top - boundaryTop - gap;
  const spaceBelow = boundaryBottom - anchorRect.bottom - gap;
  let direction = "down";
  if (spaceBelow < height && spaceAbove >= height) {
    direction = "up";
  } else if (spaceBelow < height && spaceAbove < height && spaceAbove > spaceBelow) {
    direction = "up";
  }
  const preferredTop = direction === "up"
    ? anchorRect.top - gap - height
    : anchorRect.bottom + gap;
  const top = Math.max(boundaryTop, Math.min(preferredTop, boundaryBottom - height));
  const arrowCenter = Math.max(10, Math.min(width - 10, anchorCenter - left));
  const offsetLeft = popover.hasAttribute("popover") ? 0 : panelRect.left + panel.clientLeft;
  const offsetTop = popover.hasAttribute("popover") ? 0 : panelRect.top + panel.clientTop;

  popover.dataset.tooltipDirection = direction;
  popover.style.left = String(Math.round(left - offsetLeft)) + "px";
  popover.style.top = String(Math.round(top - offsetTop)) + "px";
  popover.style.setProperty("--remote-tooltip-arrow-left", String(Math.round(arrowCenter - 6)) + "px");
  popover.style.setProperty(
    "--remote-tooltip-transform-origin",
    direction === "up" ? "bottom center" : "top center",
  );
  return true;
}

function openPlaybackMetadataPopover(wrapper) {
  if (!wrapper?.classList.contains("is-disclosable")) {
    return false;
  }
  const field = wrapper.dataset.playbackMetadataField || "";
  const textElement = wrapper.querySelector(".playback-metadata-text");
  const fullText = field === "owner"
    ? textElement?.querySelector(".owner-badge-name")?.textContent || ""
    : textElement?.textContent || "";
  if (!field || !fullText.trim() || !elements.playbackMetadataPopoverText) {
    return false;
  }

  setAudioVariantPopoverOpen(false);
  closeRemoteContextualInfo();
  closePlaybackMetadataPopover();
  state.playbackMetadataPopoverField = field;
  state.playbackMetadataPopoverAnchor = wrapper;
  elements.playbackMetadataPopoverText.textContent = fullText;
  const popover = elements.playbackMetadataPopover;
  popover.__bilikaraCloseSequence = (popover.__bilikaraCloseSequence || 0) + 1;
  // Keep a hidden painted frame for both top-layer and older WebView paths.
  popover.classList.add("is-closing");
  elements.playbackMetadataPopover.hidden = false;
  elements.playbackMetadataPopover.setAttribute("aria-hidden", "false");
  if (typeof popover.showPopover === "function") {
    popover.setAttribute("popover", "manual");
    if (!popover.matches(":popover-open")) popover.showPopover();
  }
  getComputedStyle(popover).opacity;
  wrapper.setAttribute("aria-expanded", "true");
  positionPlaybackMetadataPopover();
  popover.classList.remove("is-closing");
  popover.classList.add("is-visible");
  return true;
}

function playbackCssPixels(value) {
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) ? parsed : 0;
}

function playbackVisibleChildrenStackHeight(container) {
  if (!container) {
    return 0;
  }
  const children = [...container.children].filter((child) => (
    !child.hidden
    && !child.classList.contains("hidden")
    && getComputedStyle(child).display !== "none"
  ));
  if (!children.length) {
    return 0;
  }
  const gap = playbackCssPixels(getComputedStyle(container).rowGap);
  return children.reduce(
    (height, child) => height + child.getBoundingClientRect().height,
    0,
  ) + (gap * Math.max(0, children.length - 1));
}

function playbackMetadataLineHeight(element) {
  const style = getComputedStyle(element);
  const lineHeight = playbackCssPixels(style.lineHeight);
  if (lineHeight > 0) {
    return lineHeight;
  }
  return playbackCssPixels(style.fontSize) * 1.2;
}

function resetPlaybackMetadataFieldForMeasurement({ wrapper }) {
  wrapper.classList.remove("is-clamped", "is-disclosable", "is-marquee");
  wrapper.style.removeProperty("--playback-metadata-lines");
  wrapper.removeAttribute("role");
  wrapper.removeAttribute("tabindex");
  wrapper.removeAttribute("aria-controls");
  wrapper.removeAttribute("aria-expanded");
  wrapper.removeAttribute("aria-label");
}

function applyPlaybackMetadataAllocation(entry, naturalLines, visibleLines) {
  const { wrapper, element, labelKey } = entry;
  const lines = entry.key === "title" ? (naturalLines <= 2 ? naturalLines : 1)
    : entry.key === "owner" ? 1 : Math.max(1, Math.min(naturalLines, visibleLines));
  const expectedClipping = lines < naturalLines;
  wrapper.style.setProperty("--playback-metadata-lines", String(lines));
  wrapper.classList.toggle("is-clamped", expectedClipping);

  const clipsSingleLine = element.scrollWidth > element.clientWidth + 0.5;
  const clipsMultiline = element.scrollHeight > element.clientHeight + 0.5;
  const truncated = Boolean(expectedClipping && (
    naturalLines > lines
    || clipsSingleLine
    || clipsMultiline
  ));
  wrapper.classList.toggle("is-disclosable", truncated);
  if (entry.key === "title" && truncated) {
    wrapper.classList.remove("is-clamped");
    wrapper.classList.add("is-marquee");
    const distance = Math.max(0, element.scrollWidth - wrapper.clientWidth);
    wrapper.style.setProperty("--playback-marquee-distance", `${distance}px`);
    wrapper.style.setProperty("--playback-marquee-duration", `${Math.max(10, distance / 24 + 4)}s`);
    globalThis.BilikaraTextMarquee?.configure(wrapper, element, wrapper.clientWidth, element.scrollWidth);
  } else {
    globalThis.BilikaraTextMarquee?.reset(wrapper, element);
  }
  wrapper.dataset.naturalLines = String(naturalLines);
  wrapper.dataset.visibleLines = String(truncated ? lines : naturalLines);
  wrapper.dataset.truncated = String(truncated);
  if (truncated) {
    wrapper.setAttribute("role", "button");
    wrapper.setAttribute("tabindex", "0");
    wrapper.setAttribute("aria-controls", "playback-metadata-popover");
    wrapper.setAttribute(
      "aria-expanded",
      String(state.playbackMetadataPopoverField === entry.key),
    );
    wrapper.setAttribute("aria-label", t(labelKey));
  } else {
    wrapper.removeAttribute("role");
    wrapper.removeAttribute("tabindex");
    wrapper.removeAttribute("aria-controls");
    wrapper.removeAttribute("aria-expanded");
    wrapper.removeAttribute("aria-label");
    if (state.playbackMetadataPopoverField === entry.key) {
      closePlaybackMetadataPopover();
    }
  }
  return truncated;
}

function playbackSheetMaximumPanelHeight() {
  const panel = elements.playbackSheetPanel;
  const sheet = elements.playbackSheet;
  if (!panel || !sheet) {
    return 0;
  }
  const viewportHeight = Number(window.visualViewport?.height || window.innerHeight || 0);
  const sheetStyle = getComputedStyle(sheet);
  const viewportBound = Math.max(
    0,
    viewportHeight
      - playbackCssPixels(sheetStyle.paddingTop)
      - playbackCssPixels(sheetStyle.paddingBottom),
  );
  const cssMaximum = playbackCssPixels(getComputedStyle(panel).maxHeight);
  if (!(cssMaximum > 0)) {
    return viewportBound;
  }
  return Math.min(viewportBound, cssMaximum);
}

function playbackSheetUsesTwoColumns() {
  const primaryRect = elements.playbackSheetPrimary?.getBoundingClientRect();
  const secondaryRect = elements.playbackSheetSecondary?.getBoundingClientRect();
  return Boolean(
    primaryRect
    && secondaryRect
    && secondaryRect.left >= primaryRect.right - 1
    && Math.abs(primaryRect.top - secondaryRect.top) <= 1,
  );
}

function playbackSheetInputManipulationActive() {
  const active = document.activeElement;
  return Boolean(
    playbackSheetGesture?.active
    || state.playbackSheetSeekScrubbing
    || (
      active
      && elements.playbackSheetBody?.contains(active)
      && active.matches?.('input[type="range"], input[type="number"]')
    )
  );
}

function playbackSheetAdaptiveLayoutSignature() {
  if (!playbackSheetIsOpen()) {
    return "";
  }
  const viewport = window.visualViewport;
  const structuralVisibility = [
    elements.audioVariantBar,
    elements.playerControlPanel,
    elements.remoteAvSyncPanel,
    elements.remoteVolumePanel,
    elements.remoteKeyShiftPanel,
    elements.currentCacheState,
    elements.openRatingButton,
    document.getElementById("remote-ear-monitor"),
    document.getElementById("playback-sheet-output-notice"),
  ].map((element) => Boolean(
    element
    && !element.hidden
    && !element.classList.contains("hidden")
    && getComputedStyle(element).display !== "none"
  ));
  return JSON.stringify({
    viewportWidth: Math.round(Number(viewport?.width || window.innerWidth || 0) * 10) / 10,
    viewportHeight: Math.round(Number(viewport?.height || window.innerHeight || 0) * 10) / 10,
    viewportScale: Math.round(Number(viewport?.scale || 1) * 100) / 100,
    rootFontSize: getComputedStyle(document.documentElement).fontSize,
    bodyFontSize: getComputedStyle(document.body).fontSize,
    fonts: document.fonts?.status || "",
    language: state.language,
    item: state.currentNowPlayingSignature,
    structuralVisibility,
  });
}

function syncPlaybackSheetHeaderActionLayout() {
  const header = elements.playbackSheetPanel?.querySelector(".playback-sheet-status-header");
  const actions = header?.querySelector(".playback-sheet-status-actions");
  if (!header || !actions) {
    return false;
  }
  header.classList.remove("is-stacked-actions");
  const visibleButtons = [...actions.children].filter((button) => (
    !button.hidden
    && !button.classList.contains("hidden")
    && getComputedStyle(button).display !== "none"
  ));
  const gap = playbackCssPixels(getComputedStyle(actions).columnGap);
  const requiredWidth = visibleButtons.reduce(
    (width, button) => width + button.getBoundingClientRect().width,
    0,
  ) + gap * Math.max(0, visibleButtons.length - 1);
  const stacked = requiredWidth > actions.getBoundingClientRect().width + 0.5;
  header.classList.toggle("is-stacked-actions", stacked);
  return stacked;
}

function applyPlaybackSheetAdaptiveLayout({ preserveTransportMode = false } = {}) {
  if (!playbackSheetIsOpen()) {
    return false;
  }
  const panel = elements.playbackSheetPanel;
  const body = elements.playbackSheetBody;
  const primary = elements.playbackSheetPrimary;
  const secondary = elements.playbackSheetSecondary;
  const summary = elements.playbackSheetSummary;
  const summaryCopy = elements.playbackSheetSummaryCopy;
  const playbackGroup = elements.playbackSheetPlaybackGroup;
  const transportRow = elements.playerControlPanel?.querySelector(".player-control-row");
  const progressUnit = transportRow?.querySelector(".player-progress-unit");
  if (
    !panel
    || !body
    || !primary
    || !secondary
    || !summary
    || !summaryCopy
    || !playbackGroup
    || !transportRow
    || !progressUnit
  ) {
    return false;
  }

  const headerActionsStacked = syncPlaybackSheetHeaderActionLayout();
  const originalSpacious = panel.classList.contains("is-spacious-transport");
  if (!preserveTransportMode) {
    panel.classList.remove("is-spacious-transport");
  }
  syncPlaybackMetadataFieldVisibility();
  const metadata = playbackMetadataEntries();
  metadata.forEach(resetPlaybackMetadataFieldForMeasurement);

  const panelStyle = getComputedStyle(panel);
  const bodyStyle = getComputedStyle(body);
  const maximumPanelHeight = playbackSheetMaximumPanelHeight();
  const headerHeight = panel.querySelector(".playback-sheet-status-header")
    ?.getBoundingClientRect().height || 0;
  const bodyVerticalPadding = playbackCssPixels(bodyStyle.paddingTop)
    + playbackCssPixels(bodyStyle.paddingBottom);
  const panelVerticalBorder = playbackCssPixels(panelStyle.borderTopWidth)
    + playbackCssPixels(panelStyle.borderBottomWidth);
  const maximumBodyContentHeight = Math.max(
    0,
    maximumPanelHeight - headerHeight - bodyVerticalPadding - panelVerticalBorder,
  );
  const twoColumns = playbackSheetUsesTwoColumns();
  const secondaryNaturalHeight = playbackVisibleChildrenStackHeight(secondary);
  const bodyGap = playbackCssPixels(bodyStyle.rowGap);
  const playbackGroupCompactHeight = playbackVisibleChildrenStackHeight(playbackGroup);
  const primaryGap = playbackCssPixels(getComputedStyle(primary).rowGap);
  const availablePrimaryHeight = Math.max(
    0,
    twoColumns
      ? maximumBodyContentHeight
      : maximumBodyContentHeight - secondaryNaturalHeight - bodyGap,
  );
  const availableSummaryHeight = Math.max(
    0,
    availablePrimaryHeight
      - playbackGroupCompactHeight
      - (playbackGroupCompactHeight > 0 ? primaryGap : 0),
  );

  const naturalMetrics = metadata.map((entry) => {
    const lineHeight = playbackMetadataLineHeight(entry.element);
    const naturalHeight = Math.max(
      entry.element.scrollHeight,
      entry.element.getBoundingClientRect().height,
    );
    return {
      ...entry,
      lineHeight,
      naturalHeight,
      naturalLines: Math.max(1, Math.ceil((naturalHeight - 0.5) / lineHeight)),
    };
  });
  const naturalMetadataHeight = naturalMetrics.reduce(
    (height, entry) => height + entry.wrapper.getBoundingClientRect().height,
    0,
  );
  const fixedCopyHeight = Math.max(
    0,
    summaryCopy.scrollHeight - naturalMetadataHeight,
  );
  const coverHeight = summary.querySelector(".playback-sheet-cover")
    ?.getBoundingClientRect().height || 0;
  const metadataHeightBudget = Math.max(
    0,
    Math.max(coverHeight, availableSummaryHeight) - fixedCopyHeight,
  );
  const allocatedLines = Object.fromEntries(
    naturalMetrics.map((entry) => [entry.key, 1]),
  );
  const naturalFits = naturalMetadataHeight <= metadataHeightBudget + 0.5;
  if (naturalFits) {
    naturalMetrics.forEach((entry) => {
      allocatedLines[entry.key] = entry.naturalLines;
    });
  } else {
    let remainingHeight = Math.max(
      0,
      metadataHeightBudget - naturalMetrics.reduce(
        (height, entry) => height + entry.lineHeight,
        0,
      ),
    );
    for (const key of ["title", "requester", "owner"]) {
      const entry = naturalMetrics.find((candidate) => candidate.key === key);
      if (!entry) {
        continue;
      }
      const availableExtraLines = Math.max(0, entry.naturalLines - 1);
      const fittingExtraLines = Math.min(
        availableExtraLines,
        Math.max(0, Math.floor((remainingHeight + 0.5) / entry.lineHeight)),
      );
      allocatedLines[key] += fittingExtraLines;
      remainingHeight -= fittingExtraLines * entry.lineHeight;
      if (fittingExtraLines < availableExtraLines) {
        break;
      }
    }
  }

  const truncatedFields = [];
  naturalMetrics.forEach((entry) => {
    if (applyPlaybackMetadataAllocation(
      entry,
      entry.naturalLines,
      allocatedLines[entry.key],
    )) {
      truncatedFields.push(entry.key);
    }
  });

  const compactProgressWidth = progressUnit.getBoundingClientRect().width;
  const summaryHeight = summary.getBoundingClientRect().height;
  const compactPrimaryNaturalHeight = summaryHeight
    + (playbackGroupCompactHeight > 0 ? primaryGap : 0)
    + playbackGroupCompactHeight;
  let spaciousGroupHeight = playbackGroupCompactHeight;
  let spaciousProgressWidth = compactProgressWidth;
  let spaciousExtraHeight = 0;
  const spareHeight = availablePrimaryHeight - compactPrimaryNaturalHeight;
  let spacious = originalSpacious;

  if (!preserveTransportMode) {
    panel.classList.add("is-spacious-transport");
    spaciousGroupHeight = playbackVisibleChildrenStackHeight(playbackGroup);
    spaciousProgressWidth = progressUnit.getBoundingClientRect().width;
    panel.classList.remove("is-spacious-transport");
    spaciousExtraHeight = Math.max(0, spaciousGroupHeight - playbackGroupCompactHeight);
    const clearance = 10;
    const rangeGain = spaciousProgressWidth - compactProgressWidth;
    spacious = Boolean(
      twoColumns
      && compactPrimaryNaturalHeight + spaciousExtraHeight + clearance
        <= availablePrimaryHeight + 0.5
      && rangeGain >= 96
    );
    panel.classList.toggle("is-spacious-transport", spacious);
  }

  panel.dataset.transportLayout = spacious ? "spacious" : "compact";
  for (const column of [primary, secondary]) {
    const scrollable = twoColumns && column.scrollHeight > column.clientHeight + 1;
    column.classList.toggle("is-scrollable", scrollable);
    if (!scrollable) column.scrollTop = 0;
  }
  if (twoColumns) body.scrollTop = 0;
  panel.classList.toggle("has-scrollable-body", (twoColumns ? [primary, secondary] : [body])
    .some(node => node.scrollHeight > node.clientHeight + 1));
  panel.dataset.metadataTruncated = truncatedFields.join(",");
  state.playbackMetadataLayoutRunCount += 1;
  const primaryRect = primary.getBoundingClientRect();
  const secondaryRect = secondary.getBoundingClientRect();
  const groupRect = playbackGroup.getBoundingClientRect();
  const settingsRect = secondary.querySelector(".playback-sheet-settings-card")
    ?.getBoundingClientRect();
  state.playbackMetadataLayoutEvidence = {
    runCount: state.playbackMetadataLayoutRunCount,
    maximumPanelHeight,
    maximumBodyContentHeight,
    availablePrimaryHeight,
    compactPrimaryNaturalHeight,
    secondaryNaturalHeight,
    availableSummaryHeight,
    metadataHeightBudget,
    naturalLines: Object.fromEntries(
      naturalMetrics.map((entry) => [entry.key, entry.naturalLines]),
    ),
    visibleLines: Object.fromEntries(
      naturalMetrics.map((entry) => [
        entry.key,
        Number(entry.wrapper.dataset.visibleLines || entry.naturalLines),
      ]),
    ),
    truncatedFields,
    twoColumns,
    primaryScrollable: primary.classList.contains("is-scrollable"),
    secondaryScrollable: secondary.classList.contains("is-scrollable"),
    headerActionsStacked,
    transportLayout: panel.dataset.transportLayout,
    compactProgressWidth,
    spaciousProgressWidth,
    spaciousExtraHeight,
    spareHeight,
    primaryBottom: primaryRect.bottom,
    playbackGroupBottom: groupRect.bottom,
    secondaryBottom: secondaryRect.bottom,
    settingsBottom: settingsRect?.bottom || secondaryRect.bottom,
  };
  return true;
}

function schedulePlaybackSheetAdaptiveLayout({
  force = false,
  viewportChange = false,
  interactionEnded = false,
} = {}) {
  if (!playbackSheetIsOpen()) {
    return false;
  }
  const signature = playbackSheetAdaptiveLayoutSignature();
  if (
    !force
    && signature === state.playbackMetadataLayoutSignature
    && !state.playbackMetadataLayoutPendingSignature
  ) {
    return false;
  }
  if (
    playbackSheetInputManipulationActive()
    && !viewportChange
    && !interactionEnded
  ) {
    state.playbackMetadataLayoutDeferred = true;
    return false;
  }
  if (
    state.playbackMetadataPopoverField
    && signature !== state.playbackMetadataLayoutSignature
  ) {
    closePlaybackMetadataPopover();
  }
  state.playbackMetadataLayoutPendingSignature = signature;
  if (!state.playbackMetadataLayoutViewportChange) state.playbackMetadataLayoutViewportChange = viewportChange;
  if (!state.playbackMetadataLayoutInteractionEnded) state.playbackMetadataLayoutInteractionEnded = interactionEnded;
  if (state.playbackMetadataLayoutFrame !== null) {
    return true;
  }
  state.playbackMetadataLayoutFrame = window.requestAnimationFrame(() => {
    state.playbackMetadataLayoutFrame = null;
    const nextSignature = state.playbackMetadataLayoutPendingSignature;
    const hasViewportChange = state.playbackMetadataLayoutViewportChange;
    const hasEndedInteraction = state.playbackMetadataLayoutInteractionEnded;
    state.playbackMetadataLayoutPendingSignature = "";
    state.playbackMetadataLayoutViewportChange = false;
    state.playbackMetadataLayoutInteractionEnded = false;
    if (!playbackSheetIsOpen()) {
      return;
    }
    if (
      playbackSheetInputManipulationActive()
      && !hasViewportChange
      && !hasEndedInteraction
    ) {
      state.playbackMetadataLayoutDeferred = true;
      return;
    }
    applyPlaybackSheetAdaptiveLayout({
      preserveTransportMode: playbackSheetInputManipulationActive()
        && !hasEndedInteraction,
    });
    state.playbackMetadataLayoutSignature = nextSignature;
    state.playbackMetadataLayoutDeferred = false;
    playbackRestartMenu?.refresh();
  });
  return true;
}

function handlePlaybackSheetViewportChange() {
  if (!playbackSheetIsOpen()) {
    return;
  }
  closePlaybackMetadataPopover();
  schedulePlaybackSheetAdaptiveLayout({ force: true, viewportChange: true });
}

function renderCurrentItem(current, playbackMode) {
  if (current) {
    const requesterText = requesterBadgeText(current.requester_name);
    const ownerText = ownerLineText(localVideo?.isLocal(current) ? current.artist : current.owner_name);
    const title = String(current.display_title || "").trim();
    const playbackIdentity = [
      state.data?.playback_generation || 0,
      current.item_incarnation_id || "",
      current.id || "",
    ].join("|");
    if (
      state.playbackMetadataIdentity
      && state.playbackMetadataIdentity !== playbackIdentity
    ) {
      closePlaybackMetadataPopover();
    }
    state.playbackMetadataIdentity = playbackIdentity;
    const coverUrl = normalizedPlaybackCoverUrl(current);
    const nowPlayingSignature = JSON.stringify({
      language: state.language,
      playbackIdentity,
      title,
      requesterText,
      ownerText,
      coverUrl,
    });
    if (nowPlayingSignature !== state.currentNowPlayingSignature) {
      state.currentNowPlayingSignature = nowPlayingSignature;
      elements.currentTitle.textContent = title;
      renderListRequester(elements.currentRequester, current.requester_name, current.requester_user_id);
      renderOwnerBadgeLabel(elements.currentOwner, ownerText);
      elements.currentOwner.classList.toggle("hidden", !ownerText);
      syncPlaybackMetadataFieldVisibility();
      setPlaybackDockMarqueeText(elements.playbackDockTitle, elements.playbackDockTitleText, title);
      renderListRequester(elements.playbackDockRequesterText, current.requester_name, current.requester_user_id);
      elements.playbackDockRequester.classList.toggle("hidden", !requesterText);
      elements.playbackDock.setAttribute(
        "aria-label",
        t("remote.openPlaybackControls", { title }),
      );
      syncPlaybackCoverImage(elements.playbackDockCoverImage, coverUrl, playbackIdentity);
      syncPlaybackCoverImage(elements.playbackSheetCoverImage, coverUrl, playbackIdentity);
      elements.currentMeta.textContent = ""; // 不显示 log 避免高度抖动
      schedulePlaybackDockMarquee();
    }
    // The same song can change owner (a departed owner becomes null) without
    // changing its label; refresh only the requester tone, marquee copy included.
    for (const node of [elements.currentRequester, elements.playbackDockRequesterText,
      elements.playbackDockRequester?.querySelector?.(":scope > .text-marquee-copy")]) {
      if (node) renderListRequester(node, current.requester_name, current.requester_user_id);
    }

    elements.playbackDock.classList.remove("hidden");
    elements.playbackDock.setAttribute("aria-hidden", "false");
    elements.playbackDock.classList.remove("is-idle");
    elements.remoteShell?.classList.add("has-playback-dock");

    renderCurrentPlaybackState(current);
    try {
      maybeUpdateRemoteRatingPrompt(current);
    } catch (error) {
      console.warn("Rating prompt update failed in renderCurrentItem:", error);
    }
    syncCurrentCacheState(current);

    elements.currentMeta.textContent = ""; // 不显示 log 避免高度抖动
    return;
  }

  if (state.currentNowPlayingSignature !== "__empty__") {
    state.currentNowPlayingSignature = "__empty__";
    state.playbackMetadataIdentity = "";
    closePlaybackMetadataPopover();
    clearCurrentPlaybackClock();
    elements.currentTitle.textContent = t("remote.noCurrentSong");
    renderListRequester(elements.currentRequester, "");
    resetPlaybackDockMarquees();
    setPlaybackDockMarqueeText(elements.playbackDockTitle, elements.playbackDockTitleText, t("remote.noCurrentSong"));
    renderListRequester(elements.playbackDockRequesterText, "");
    elements.playbackDockRequester.classList.add("hidden");
    elements.playbackDock.setAttribute("aria-label", t("remote.openPlaybackControls", { title: t("remote.noCurrentSong") }));
    elements.playbackDock.classList.remove("hidden");
    elements.playbackDock.setAttribute("aria-hidden", "false");
    elements.playbackDock.classList.add("is-idle");
    elements.remoteShell?.classList.add("has-playback-dock");
    syncPlaybackCoverImage(elements.playbackDockCoverImage, "", "__empty__");
    syncPlaybackCoverImage(elements.playbackSheetCoverImage, "", "__empty__");
    if (elements.currentOwner) {
      elements.currentOwner.textContent = "";
      elements.currentOwner.classList.add("hidden");
    }
    syncPlaybackMetadataFieldVisibility();
    syncCurrentCacheState(null);
    elements.currentMeta.textContent = t("remote.noCurrentHint");
  }
}

function renderCurrentRatingButton(current) {
  const button = elements.openRatingButton;
  if (!button) return;
  if (button.classList.contains("hidden")) button.classList.remove("hidden");
  // Opening a rating is navigation; the dialog independently guards actual
  // submission, including previous-song and view-only empty-session states.
  button.disabled = nothingToRate(current);
  const label = t("rating.rate");
  const title = t(button.disabled ? "rating.bilibiliOnly" : "rating.rateTitle");
  if (button.textContent !== label) button.textContent = label;
  if (button.title !== title) button.title = title;
  if (button.hasAttribute("aria-busy")) button.removeAttribute("aria-busy");
  refreshOpenRatingPrompt(current);
}

function audioVariantsForItem(item) {
  if (!item || !Array.isArray(item.audio_variants)) {
    return [];
  }
  return item.audio_variants.filter(
    (variant) => variant && variant.audio_url,
  );
}

function variantIdForLabel(page, label, index) {
  const normalized = String(label || "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "_")
    .replace(/^_+|_+$/g, "");
  const suffix = normalized || `track_${index + 1}`;
  return `p${Math.max(1, Number(page || index + 1))}_${suffix}`;
}

function availablePartEntriesForItem(item) {
  if (!item) {
    return [];
  }
  const pages = Array.isArray(item.available_pages) && item.available_pages.length
    ? item.available_pages
    : item.selected_pages;
  const parts = Array.isArray(item.available_parts) && item.available_parts.length
    ? item.available_parts
    : item.selected_parts;
  const durations = Array.isArray(item.available_durations) && item.available_durations.length
    ? item.available_durations
    : item.selected_durations;
  if (!Array.isArray(pages) || !Array.isArray(parts) || pages.length <= 1) {
    return null;
  }
  return pages
    .map((page, index) => {
      const numericPage = Number(page || 0);
      if (!numericPage) {
        return null;
      }
      const label = String(parts[index] || `P${numericPage}`).trim() || `P${numericPage}`;
      return {
        page: numericPage,
        label,
        duration: Number(durations[index] || 0),
        id: variantIdForLabel(numericPage, label, index),
        bound: Array.isArray(item.selected_pages)
          ? item.selected_pages.some((selectedPage) => Number(selectedPage) === numericPage)
          : false,
      };
    })
    .filter(Boolean);
}

function partOptionsForItem(item) {
  if (localVideo?.isLocal(item)) return audioVariantsForItem(item).map((track, index) => ({
    ...track, bound: true, label: track.label || t("localVideo.track", {count:index + 1}),
  }));
  const availableParts = availablePartEntriesForItem(item);
  if (!availableParts?.length) {
    return [];
  }
  const cachedVariants = [...audioVariantsForItem(item), ...(window.BilikaraPartSelector?.supplementVariants(state.data, item) || [])];
  const cachedVariantsById = new Map(
    // The files of a part that was cached afterwards include new copies of the
    // tracks the song has already. The song plays from its own files: they win.
    [...cachedVariants].reverse().map((variant) => [String(variant.id || "").trim(), variant]),
  );
  return availableParts.map((entry) => {
    const cachedVariant = cachedVariantForPartEntry(entry, cachedVariantsById, cachedVariants);
    return {
      ...entry,
      bound: entry.bound || Boolean(cachedVariant),
      id: String(cachedVariant?.id || entry.id || "").trim(),
      audio_url: String(cachedVariant?.audio_url || ""),
      // LEGACY: cachedVariant.media_url used to point to a muxed MP4 variant.
      // Remote controls only need to know whether split audio_url exists.
      // media_url: String(cachedVariant?.media_url || ""),
    };
  });
}

function audioVariantPageNumber(variant) {
  const directPage = Number(variant?.page || 0);
  if (Number.isFinite(directPage) && directPage > 0) {
    return directPage;
  }
  const idMatch = String(variant?.id || "").trim().match(/^p(\d+)(?:_|$)/i);
  return idMatch ? Number(idMatch[1] || 0) : 0;
}

function cachedVariantForPartEntry(entry, cachedVariantsById, cachedVariants) {
  const exactMatch = cachedVariantsById.get(String(entry?.id || "").trim());
  if (exactMatch) {
    return exactMatch;
  }
  const page = Number(entry?.page || 0);
  if (!page) {
    return null;
  }
  return cachedVariants.find((variant) => audioVariantPageNumber(variant) === page) || null;
}

function selectedAudioVariantForItem(item) {
  const variants = partOptionsForItem(item).filter((variant) => variant.bound);
  if (!variants.length) {
    return null;
  }
  const selectedId = String(item.selected_audio_variant_id || "").trim();
  return variants.find((variant) => variant.id === selectedId) || variants[0];
}

function audioVariantSwitchLocked() {
  return state.audioVariantSwitchInFlight || Date.now() < state.audioVariantSwitchUnlockAt;
}

function scheduleAudioVariantSwitchUnlock() {
  if (state.audioVariantSwitchTimer) {
    window.clearTimeout(state.audioVariantSwitchTimer);
    state.audioVariantSwitchTimer = null;
  }
  const remainingMs = Math.max(0, state.audioVariantSwitchUnlockAt - Date.now());
  state.audioVariantSwitchTimer = window.setTimeout(() => {
    state.audioVariantSwitchUnlockAt = 0;
    state.audioVariantSwitchTimer = null;
    if (state.data) {
      renderAudioVariantBar(state.data.current_item, frontendPlaybackMode(state.data.playback_mode));
    }
  }, remainingMs);
}

function audioVariantPopover() {
  return elements.audioVariantPopover;
}

function clearAudioVariantPopoverPosition() {
  const popover = audioVariantPopover();
  if (!popover) {
    return;
  }
  popover.style.left = "";
  popover.style.top = "";
  popover.style.width = "";
  popover.style.maxHeight = "";
  popover.classList.remove("is-scrollable");
  popover.scrollTop = 0;
  delete popover.dataset.popoverDirection;
}

function positionAudioVariantPopover() {
  if (!state.audioVariantBarExpanded) {
    return;
  }
  const popover = audioVariantPopover();
  const panel = elements.playbackSheetPanel?.getBoundingClientRect?.();
  if (!popover || popover.hidden || !panel) {
    return;
  }
  const anchor = elements.audioVariantBar.getBoundingClientRect();
  const scrollOwner = elements.playbackSheetBody?.getBoundingClientRect?.();
  const topBoundary = scrollOwner?.top ?? 0;
  const bottomBoundary = scrollOwner?.bottom ?? window.innerHeight;
  const gap = 8;
  const inset = 8;
  const spaceBelow = Math.max(0, bottomBoundary - anchor.bottom - gap - inset);
  const spaceAbove = Math.max(0, anchor.top - topBoundary - gap - inset);
  const width = Math.min(anchor.width, Math.max(0, panel.width - inset * 2));
  const left = Math.max(inset, Math.min(anchor.left - panel.left, panel.width - width - inset));
  popover.style.left = String(left) + "px";
  popover.style.width = String(width) + "px";
  popover.style.maxHeight = "none";
  const popoverStyle = window.getComputedStyle(popover);
  const borderHeight = (Number.parseFloat(popoverStyle.borderTopWidth) || 0)
    + (Number.parseFloat(popoverStyle.borderBottomWidth) || 0);
  const naturalHeight = Math.ceil((popover.scrollHeight || 0) + borderHeight);
  const preferredVisibleHeight = Math.min(naturalHeight, 224);
  const minimumUsefulHeight = Math.min(preferredVisibleHeight, 132);
  const direction = spaceAbove >= minimumUsefulHeight ? "up" : "down";
  const availableHeight = direction === "down" ? spaceBelow : spaceAbove;
  popover.dataset.popoverDirection = direction;
  const visibleHeight = Math.max(44, Math.min(naturalHeight, availableHeight, 240));
  popover.style.maxHeight = String(visibleHeight) + "px";
  const scrollable = (popover.scrollHeight || 0) > visibleHeight - borderHeight + 1;
  popover.classList.toggle("is-scrollable", scrollable);
  if (!scrollable) popover.scrollTop = 0;
  popover.style.top = String(
    direction === "up"
      ? anchor.top - panel.top - gap - visibleHeight
      : anchor.bottom - panel.top + gap,
  ) + "px";
  window.BilikaraPartSelector?.syncLabels(popover);
}

function setAudioVariantPopoverOpen(open, { restoreFocus = false } = {}) {
  const popover = audioVariantPopover();
  const toggleButton = elements.audioVariantBar.querySelector(".audio-variant-toggle");
  const nextOpen = Boolean(open && popover && toggleButton)
    && !elements.audioVariantBar.classList.contains("is-inline");
  state.audioVariantBarExpanded = nextOpen;
  elements.audioVariantBar.classList.toggle("is-expanded", nextOpen);
  toggleButton?.classList.toggle("is-expanded", nextOpen);
  toggleButton?.setAttribute("aria-expanded", String(nextOpen));
  toggleButton?.setAttribute("aria-label", nextOpen ? t("player.collapseParts") : t("player.expandParts"));
  if (popover) {
    popover.hidden = !nextOpen;
    popover.setAttribute("aria-hidden", String(!nextOpen));
  }
  if (!nextOpen) {
    if (popover) {
      const sequence = popover.__closeSequence = (popover.__closeSequence || 0) + 1;
      Promise.allSettled((popover.getAnimations?.() || []).map(animation => animation.finished)).then(() => {
        if (!state.audioVariantBarExpanded && popover.__closeSequence === sequence) clearAudioVariantPopoverPosition();
      });
    }
    if (restoreFocus) {
      toggleButton?.focus?.({ preventScroll: true });
    }
    return;
  }
  window.requestAnimationFrame(positionAudioVariantPopover);
}

function syncAudioVariantLayout() {
  const bar = elements.audioVariantBar;
  const list = bar?.querySelector(".audio-variant-list");
  if (!list || !bar.clientWidth) return;
  bar.classList.add("is-inline");
  const buttons = [...list.children];
  buttons.forEach(button => button.classList.remove("hidden"));
  const fits = list.scrollWidth <= list.clientWidth + 1;
  if (fits) {
    setAudioVariantPopoverOpen(false);
  } else {
    bar.classList.remove("is-inline");
    const available = list.clientWidth;
    const gap = playbackCssPixels(getComputedStyle(list).columnGap);
    const selected = buttons.find(button => button.classList.contains("active")) || buttons[0];
    let used = selected?.getBoundingClientRect().width || 0;
    for (const button of buttons) {
      if (button === selected) continue;
      const width = button.getBoundingClientRect().width;
      const show = used + gap + width <= available + 1;
      button.classList.toggle("hidden", !show);
      if (show) used += gap + width;
    }
  }
}

// A settings row can appear or grow while the sheet is open. Without a new
// measurement the panel keeps refusing vertical touch panning.
if (typeof ResizeObserver === "function" && elements.playbackSheetSecondary) {
  const settingsCard = elements.playbackSheetSecondary.querySelector(".playback-sheet-settings-card");
  if (settingsCard) new ResizeObserver(() => schedulePlaybackSheetAdaptiveLayout({ force: true })).observe(settingsCard);
}
if (typeof ResizeObserver === "function" && elements.audioVariantBar) {
  new ResizeObserver(syncAudioVariantLayout).observe(elements.audioVariantBar);
}
document.fonts?.ready?.then(syncAudioVariantLayout);

function renderAudioVariantBar(currentItem, playbackMode) {
  const variants = currentItem && playbackMode === "local" ? partOptionsForItem(currentItem) : [];
  window.BilikaraPartSelector?.renderCastStatus(state.data?.media_output, variants.length > 1);
  if (playbackMode !== "local" || !currentItem) {
    state.audioVariantBarRenderSignature = "";
    setAudioVariantPopoverOpen(false);
    elements.audioVariantBar.replaceChildren();
    elements.audioVariantPopover?.replaceChildren();
    elements.audioVariantBar.classList.add("hidden");
    state.audioVariantBarItemId = "";
    return;
  }

  if (variants.length <= 1) {
    state.audioVariantBarRenderSignature = "";
    setAudioVariantPopoverOpen(false);
    elements.audioVariantBar.replaceChildren();
    elements.audioVariantPopover?.replaceChildren();
    elements.audioVariantBar.classList.add("hidden");
    state.audioVariantBarItemId = currentItem.id;
    return;
  }

  if (state.audioVariantBarItemId !== currentItem.id) {
    setAudioVariantPopoverOpen(false);
    state.audioVariantBarItemId = currentItem.id;
  }

  const selectedVariant = selectedAudioVariantForItem(currentItem);
  const buttonsDisabled = audioVariantSwitchLocked();
  const paintCache = () => window.BilikaraPartSelector?.paintProgress(
    [elements.audioVariantBar, elements.audioVariantPopover], state.data, currentItem, buttonsDisabled,
    (message, error = true) => setFormMessage(message, error),
  );
  paintCache();

  const signature = JSON.stringify({ itemId: currentItem.id, language: state.language,
    selected: selectedVariant?.id || "", buttonsDisabled,
    variants: variants.map(({ id, label, page, bound }) => ({ id, label, page, bound })),
  });
  if (signature === state.audioVariantBarRenderSignature) return;
  state.audioVariantBarRenderSignature = signature;
  const scrollTop = elements.audioVariantPopover?.scrollTop || 0;
  elements.audioVariantBar.replaceChildren();

  const toggleButton = document.createElement("button");
  toggleButton.type = "button";
  toggleButton.className = "audio-variant-toggle";
  toggleButton.dataset.action = "toggle-audio-variants";
  toggleButton.setAttribute("aria-controls", "audio-variant-popover");
  toggleButton.setAttribute("aria-haspopup", "true");
  const toggleIcon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  toggleIcon.setAttribute("viewBox", "0 0 24 24");
  toggleIcon.setAttribute("aria-hidden", "true");
  const togglePath = document.createElementNS("http://www.w3.org/2000/svg", "path");
  togglePath.setAttribute("d", "m6 9 6 6 6-6");
  togglePath.setAttribute("fill", "none");
  togglePath.setAttribute("stroke", "currentColor");
  togglePath.setAttribute("stroke-linecap", "round");
  togglePath.setAttribute("stroke-linejoin", "round");
  togglePath.setAttribute("stroke-width", "2");
  toggleIcon.appendChild(togglePath);
  toggleButton.appendChild(toggleIcon);

  const list = document.createElement("div");
  list.className = "audio-variant-list";
  variants.forEach((variant) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "audio-variant-button";
    const label = document.createElement("span");
    label.className = "audio-variant-button-label";
    const text = document.createElement("span");
    text.className = "audio-variant-button-text";
    text.textContent = variant.label || variant.id;
    label.append(text);
    button.title = text.textContent;
    button.appendChild(label);
    button.dataset.itemId = currentItem.id;
    button.dataset.variantId = variant.id;
    button.dataset.page = String(variant.page || "");
    button.dataset.bound = String(Boolean(variant.bound));
    button.disabled = variant.bound ? buttonsDisabled : false;
    const active = Boolean(variant.bound && variant.id === selectedVariant?.id);
    button.classList.toggle("active", active);
    button.setAttribute("aria-pressed", String(active));
    button.classList.toggle("pending-bind", !variant.bound);
    list.appendChild(button);
  });

  elements.audioVariantPopover?.replaceChildren(list.cloneNode(true));
  elements.audioVariantBar.append(list, toggleButton);
  paintCache();
  elements.audioVariantBar.classList.remove("hidden");
  syncAudioVariantLayout();
  setAudioVariantPopoverOpen(state.audioVariantBarExpanded);
  if (elements.audioVariantPopover) elements.audioVariantPopover.scrollTop = scrollTop;
  window.BilikaraPartSelector?.syncLabels(elements.audioVariantBar);
}

function boundedRemoteVolumePercent(volumePercent) {
  const numeric = Number(volumePercent);
  if (!Number.isFinite(numeric)) {
    return null;
  }
  return Math.max(0, Math.min(500, Math.round(numeric)));
}

function serverRemoteAvOffsetMs(playerSettings = state.data?.player_settings) {
  return Number(playerSettings?.av_delay?.effective_delay_ms ?? playerSettings?.av_offset_ms ?? 0);
}

function currentRemoteAvOffsetMs(playerSettings = state.data?.player_settings) {
  return serverRemoteAvOffsetMs(playerSettings);
}

function serverRemoteKeyShift(playerSettings = state.data?.player_settings) {
  return Math.max(-6, Math.min(6, Number(playerSettings?.key_shift ?? 0)));
}

function currentRemoteKeyShift(playerSettings = state.data?.player_settings) {
  if (state.remoteLocalKeyShift !== null && Date.now() < state.remoteKeyShiftEchoSuppressUntil) {
    return state.remoteLocalKeyShift;
  }
  state.remoteLocalKeyShift = null;
  return serverRemoteKeyShift(playerSettings);
}

function markRemoteKeyShiftWrite(keyShift) {
  state.remoteLocalKeyShift = Math.max(-6, Math.min(6, Number(keyShift || 0)));
  state.remoteKeyShiftEchoSuppressUntil = Date.now() + playerSettingsEchoSuppressMs;
  state.remoteKeyShiftSaveSeq += 1;
  return state.remoteKeyShiftSaveSeq;
}

// Rust refuses playback parameters while the Pure K room holds playback.
function remotePlaybackWriteMessage(error) {
  // The song changed while the write was on its way. The new song's own values
  // are on screen, so there is nothing to report (the Host drops it as well).
  if (error?.code === "stale_item") return "";
  return error?.code === "cast_yielded" ? t("cast.handoff.request.cast_yielded") : error?.message;
}

async function setRemoteKeyShift(keyShift) {
  if (Boolean(globalThis.BilikaraMediaOutput?.handoffHeld?.(state.data))) {
    renderRemoteKeyShiftControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
    return;
  }
  // Hosts take whole steps only, and an Internet room drops a client that sends
  // anything else. A focused field keeps its draft, so show the value in use.
  const boundedKeyShift = Math.max(-6, Math.min(6, Math.round(Number(keyShift)) || 0));
  const currentValue = currentRemoteKeyShift();
  if (elements.remoteKeyShiftInput) elements.remoteKeyShiftInput.value = String(boundedKeyShift);
  // Nothing to send. A request on its way for this value still answers for it.
  if (boundedKeyShift === currentValue) return;

  const requestSeq = markRemoteKeyShiftWrite(boundedKeyShift);
  renderRemoteKeyShiftControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
  try {
    const nextData = await apiPost("/api/player/key-shift", {
      key_shift: boundedKeyShift,
      expected_item_incarnation_id: state.data?.current_item?.item_incarnation_id || "",
    });
    if (requestSeq !== state.remoteKeyShiftSaveSeq) {
      return;
    }
    applyStateSnapshot(nextData);
  } catch (error) {
    if (requestSeq !== state.remoteKeyShiftSaveSeq) {
      return;
    }
    state.remoteLocalKeyShift = null;
    state.remoteKeyShiftEchoSuppressUntil = 0;
    if (elements.remoteKeyShiftInput?.value === String(boundedKeyShift)) {
      elements.remoteKeyShiftInput.value = String(currentRemoteKeyShift());
    }
    setFormMessage(remotePlaybackWriteMessage(error), true);
    renderRemoteKeyShiftControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
  }
}

function serverRemoteVolumePercent(playerSettings = state.data?.player_settings) {
  return Math.max(0, Math.min(500, Number(playerSettings?.volume_percent ?? 100)));
}

function currentRemoteVolumePercent(playerSettings = state.data?.player_settings) {
  const output = state.data?.media_output;
  const control = globalThis.BilikaraVolumeControl;
  const level = control?.receiverLevel(output);
  if (control?.receiverMode(output)) return state.remoteLocalVolumePercent ?? level?.percent ?? null;
  if (level) return level.percent;
  if (control?.networkVolumeUnavailable(output)) return null;
  if (state.remoteLocalVolumePercent !== null && Date.now() < state.remoteSettingsEchoSuppressUntil) {
    return state.remoteLocalVolumePercent;
  }
  state.remoteLocalVolumePercent = null;
  return serverRemoteVolumePercent(playerSettings);
}

function serverRemoteMuted(playerSettings = state.data?.player_settings) {
  return Boolean(playerSettings?.is_muted);
}

function currentRemoteMuted(playerSettings = state.data?.player_settings) {
  const output = state.data?.media_output;
  const control = globalThis.BilikaraVolumeControl;
  const level = control?.receiverLevel(output);
  if (control?.receiverMode(output)) return state.remoteLocalMuted ?? level?.muted ?? false;
  if (control?.networkVolumeUnavailable(output)) return level?.muted ?? false;
  if (state.remoteLocalMuted !== null && Date.now() < state.remoteSettingsEchoSuppressUntil) {
    return state.remoteLocalMuted;
  }
  state.remoteLocalMuted = null;
  return serverRemoteMuted(playerSettings);
}

function markRemoteVolumeWrite(payload) {
  if (payload.volume_percent !== undefined) {
    state.remoteLocalVolumePercent = payload.volume_percent;
  }
  if (payload.is_muted !== undefined) {
    state.remoteLocalMuted = payload.is_muted;
  }
  state.remoteSettingsEchoSuppressUntil = Date.now() + playerSettingsEchoSuppressMs;
  state.remoteVolumeSaveSeq += 1;
  return state.remoteVolumeSaveSeq;
}

function setRangeFillPercent(input, percent) {
  if (!input) {
    return;
  }
  const normalizedPercent = Math.max(0, Math.min(100, Number(percent || 0)));
  input.style.setProperty("--range-fill-percent", `${normalizedPercent}%`);
}

function setRemoteIconVisibility(button, attribute, visibleValue) {
  button?.querySelectorAll(`[${attribute}]`).forEach((icon) => {
    icon.classList.toggle("hidden", icon.getAttribute(attribute) !== visibleValue);
  });
}

// As on the Host: a receiver that gets the media unprocessed (neither L1 nor
// the composited picture) cannot follow pitch and delay. The controls are
// disabled and the help beside them says why.
function renderRemoteDspAvailability(panel, helpKey) {
  const reason = globalThis.BilikaraMediaOutput?.dspUnavailable?.(state.data?.media_output);
  const unavailable = Boolean(reason);
  const help = panel.querySelector(".remote-setting-header .remote-tooltip-bubble");
  if (!help) return unavailable;
  const key = reason || helpKey;
  if (help.dataset.i18n !== key) {
    help.dataset.i18n = key;
    setTextContent(help, key);
  }
  for (const control of panel.querySelectorAll(".remote-setting-controls input, .remote-setting-controls button")) {
    if (unavailable) control.setAttribute("aria-describedby", help.id);
    else control.removeAttribute("aria-describedby");
  }
  return unavailable;
}

function renderRemoteAvSyncControls(playbackMode, playerSettings) {
  if (!elements.remoteAvSyncPanel || !elements.remoteAvOffsetInput) {
    return;
  }
  const isLocalMode = playbackMode === "local";
  elements.remoteAvSyncPanel.classList.toggle("hidden", !isLocalMode);
  const offsetMs = currentRemoteAvOffsetMs(playerSettings);
  const delayState = playerSettings?.av_delay || {};
  // A Pure K room handoff holds playback parameters with playback itself.
  const held = renderRemoteDspAvailability(elements.remoteAvSyncPanel, "player.avSyncHint")
    || Boolean(globalThis.BilikaraMediaOutput?.handoffHeld?.(state.data));
  elements.remoteAvOffsetInput.disabled = state.remoteAvDelaySaving || held;
  elements.remoteAvSyncPanel.querySelectorAll("button[data-av-step]").forEach((button) => {
    button.disabled = state.remoteAvDelaySaving || held;
  });
  if (elements.remoteAvOffsetResetButton) {
    elements.remoteAvOffsetResetButton.disabled = state.remoteAvDelaySaving || held || !Boolean(delayState.has_local_adjustment);
  }
  if (elements.remoteAvDelayLockButton) {
    const locked = Boolean(delayState.locked);
    const hasLocal = Boolean(delayState.has_local_adjustment);
    setRemoteIconVisibility(
      elements.remoteAvDelayLockButton,
      "data-av-lock-icon",
      locked ? "locked" : "unlocked",
    );
    elements.remoteAvDelayLockButton.disabled = state.remoteAvDelaySaving || held || !Boolean(delayState.lock_button_enabled);
    elements.remoteAvDelayLockButton.dataset.locked = String(locked);
    elements.remoteAvDelayLockButton.dataset.hasLocal = String(hasLocal);
    elements.remoteAvDelayLockButton.setAttribute("aria-pressed", String(locked));
    const labelKey = locked
      ? hasLocal ? "player.unlockAvDelayAdjusted" : "player.unlockAvDelay"
      : hasLocal ? "player.lockAvDelayAdjusted" : "player.lockAvDelay";
    elements.remoteAvDelayLockButton.dataset.i18nAriaLabel = labelKey;
    elements.remoteAvDelayLockButton.setAttribute("aria-label", t(labelKey));
    elements.remoteAvDelayLockButton.title = t(labelKey);
  }
  if (document.activeElement !== elements.remoteAvOffsetInput || state.remoteAvDelaySaving) {
    elements.remoteAvOffsetInput.value = String(offsetMs);
  }
}

function renderRemoteVolumeControls(playbackMode, playerSettings) {
  if (!elements.remoteVolumePanel || !elements.remoteVolumeSlider || !elements.remoteVolumeMuteButton || !elements.remoteVolumeValue) {
    return;
  }
  const isLocalMode = playbackMode === "local";
  elements.remoteVolumePanel.classList.toggle("hidden", !isLocalMode);
  const volumePercent = currentRemoteVolumePercent(playerSettings);
  const isMuted = currentRemoteMuted(playerSettings);
  const volumeControl = globalThis.BilikaraVolumeControl;
  const output = state.data?.media_output;
  const unavailable = volumeControl?.networkVolumeUnavailable(output);
  if (volumeControl?.renderAvailability(elements.remoteVolumeSlider, unavailable, output)) {
    setFormMessage(t("mediaOutput.volumeReceiverFailed"), true);
  }
  volumeControl?.render(elements.remoteVolumeSlider, elements.remoteVolumeValue, volumePercent, output, t);
  const muteLabel = isMuted ? t("player.unmute") : t("player.mute");
  setRemoteIconVisibility(
    elements.remoteVolumeMuteButton,
    "data-volume-icon",
    isMuted ? "muted" : "unmuted",
  );
  elements.remoteVolumeMuteButton.setAttribute("aria-label", muteLabel);
  elements.remoteVolumeMuteButton.setAttribute("title", muteLabel);
  elements.remoteVolumeMuteButton.classList.toggle("is-muted", isMuted);
}

function renderRemoteKeyShiftControls(playbackMode, playerSettings) {
  if (!elements.remoteKeyShiftPanel || !elements.remoteKeyShiftInput) {
    return;
  }
  const isLocalMode = playbackMode === "local";
  elements.remoteKeyShiftPanel.classList.toggle("hidden", !isLocalMode);
  const keyShift = currentRemoteKeyShift(playerSettings);
  if (document.activeElement !== elements.remoteKeyShiftInput) {
    elements.remoteKeyShiftInput.value = String(keyShift);
  }
  const held = renderRemoteDspAvailability(elements.remoteKeyShiftPanel, "player.keyShiftHint")
    || Boolean(globalThis.BilikaraMediaOutput?.handoffHeld?.(state.data));
  for (const control of [elements.remoteKeyShiftInput, elements.remoteKeyShiftDecButton, elements.remoteKeyShiftIncButton]) {
    if (control) control.disabled = held;
  }
  if (elements.remoteKeyShiftResetButton) {
    elements.remoteKeyShiftResetButton.disabled = held || keyShift === 0;
  }
}

function openBindingSheet(intent, payload) {
  const pages = Array.isArray(payload?.pages) ? payload.pages : [];
  if (!pages.length) {
    setFormMessage(t("binding.readFailed"), true);
    return;
  }
  retireTransientPlaybackModalForModal();
  state.bindingIntent = {
    ...intent,
    binding: payload,
    focusElement: intent?.focusElement || document.activeElement,
  };
  elements.bindingSheetVideoOptions.innerHTML = "";
  elements.bindingSheetAudioOptions.innerHTML = "";
  // The video part has a default; the audio choice is always the reader's.
  state.bindingAccordion.video = false;
  state.bindingAccordion.audio = true;

  const preferredPage = Number(payload.preferred_page || pages[0]?.page || 1);
  pages.forEach((entry) => {
    elements.bindingSheetVideoOptions.appendChild(renderBindingOption("radio", "binding-video-page", entry, Number(entry.page) === preferredPage));
    elements.bindingSheetAudioOptions.appendChild(renderBindingOption("checkbox", "binding-audio-page", entry, false));
  });
  renderBindingAccordion();

  state.bindingSheetOpen = true;
  remoteModalOpened("binding");
  elements.bindingSheet.classList.remove("hidden");
  elements.bindingSheet.setAttribute("aria-hidden", "false");
  requestAnimationFrame(() => {
    if (!state.bindingSheetOpen) return;
    elements.bindingSheet.classList.add("is-open");
    elements.bindingSheetClose?.focus({ preventScroll: true });
  });
}

function closeBindingSheet() {
  const opener = state.bindingIntent?.focusElement;
  state.bindingSheetOpen = false;
  state.bindingIntent = null;
  state.bindingAccordion.video = false;
  state.bindingAccordion.audio = false;
  elements.bindingSheet.classList.remove("is-open");
  elements.bindingSheet.setAttribute("aria-hidden", "true");
  if (opener?.isConnected) opener.focus({ preventScroll: true });
  window.setTimeout(() => {
    if (state.bindingSheetOpen) {
      return;
    }
    elements.bindingSheet.classList.add("hidden");
    remoteModalClosed("binding");
    elements.bindingSheetVideoOptions.innerHTML = "";
    elements.bindingSheetAudioOptions.innerHTML = "";
    renderBindingAccordion();
  }, 280);
}

function selectedGatchaFavlistFolderIds() {
  return [...(elements.gatchaFavlistSheetOptions?.querySelectorAll('input[name="gatcha-favlist-folder"]:checked') || [])]
    .map((input) => String(input.value || "").trim())
    .filter(Boolean);
}

function renderGatchaFavlistOption(folder) {
  const label = document.createElement("label");
  label.className = "binding-option";

  const input = document.createElement("input");
  input.type = "checkbox";
  input.name = "gatcha-favlist-folder";
  input.value = String(folder.id || "");
  input.checked = Boolean(folder.selected);

  const copy = document.createElement("div");
  const title = document.createElement("div");
  title.className = "binding-option-title";
  title.textContent = folder.title || t("favlist.folderWithId", { id: folder.id || "" });
  const meta = document.createElement("div");
  meta.className = "binding-option-meta";
  const count = Number(folder.media_count || 0);
  meta.textContent = t(folder.selected ? "favlist.mediaCountSelected" : "favlist.mediaCount", { count: count || 0 });
  copy.append(title, meta);

  label.append(input, copy);
  return label;
}

function openGatchaFavlistSheet(uid, payload, { messageTarget = "sources-favorites" } = {}) {
  const folders = Array.isArray(payload?.folders) ? payload.folders : [];
  if (!folders.length) {
    setSourceManagementMessage(messageTarget, t("favlist.none"), true);
    return false;
  }
  retireTransientPlaybackModalForModal();
  state.gatchaFavlistIntent = { uid, folders, messageTarget };
  elements.gatchaFavlistSheetText.textContent = t("favlist.chooseForUid", {
    uid: payload?.uid || uid,
    count: payload?.public_folder_count || folders.length,
  });
  elements.gatchaFavlistSheetOptions.innerHTML = "";
  folders.forEach((folder) => {
    elements.gatchaFavlistSheetOptions.appendChild(renderGatchaFavlistOption(folder));
  });
  state.gatchaFavlistSheetOpen = true;
  remoteModalOpened("gatchaFavlist");
  elements.gatchaFavlistSheet.classList.remove("hidden");
  elements.gatchaFavlistSheet.setAttribute("aria-hidden", "false");
  requestAnimationFrame(() => {
    elements.gatchaFavlistSheet.classList.add("is-open");
  });
  return true;
}

function closeGatchaFavlistSheet() {
  state.gatchaFavlistSheetOpen = false;
  state.gatchaFavlistIntent = null;
  elements.gatchaFavlistSheet.classList.remove("is-open");
  elements.gatchaFavlistSheet.setAttribute("aria-hidden", "true");
  window.setTimeout(() => {
    if (state.gatchaFavlistSheetOpen) {
      return;
    }
    elements.gatchaFavlistSheet.classList.add("hidden");
    remoteModalClosed("gatchaFavlist");
    elements.gatchaFavlistSheetOptions.innerHTML = "";
  }, 280);
}

function poolConfigFolderId(folder) {
  return String(folder?.id || folder?.folder_id || "").trim();
}

function poolConfigSetMessage(message, isError = false) {
  setAppMessage(message, isError);
}

function updatePoolConfigWeightLabel() {
  const uidWeight = Math.max(0, Math.min(100, Number(elements.poolConfigWeightSlider?.value || 50)));
  setRangeFillPercent(elements.poolConfigWeightSlider, uidWeight);
  window.BilikaraCatalogCategories?.syncPoolBalance(elements.poolConfigSheet, t);
}

function renderPoolConfigOption({ type, id, title, meta, checked }) {
  const label = document.createElement("label");
  label.className = "binding-option pool-config-option";

  const input = document.createElement("input");
  input.type = "checkbox";
  input.name = type === "uid" ? "gatcha-pool-uid" : "gatcha-pool-favlist";
  input.value = String(id || "");
  input.checked = Boolean(checked);
  input.disabled = state.poolConfigLoading || state.poolConfigSaving;

  const copy = document.createElement("div");
  const titleEl = document.createElement("div");
  titleEl.className = "binding-option-title";
  titleEl.textContent = title || id;
  const metaEl = document.createElement("div");
  metaEl.className = "binding-option-meta";
  metaEl.textContent = meta || "";
  copy.append(titleEl, metaEl);
  label.append(input, copy);
  return label;
}

function renderPoolConfigSheet() {
  const data = state.poolConfigData || {};
  window.BilikaraCatalogCategories?.renderScope(elements.poolConfigScope, data.scope,
    state.poolConfigSaving || !Array.isArray(data.uid_options), t);
  const excludedUids = new Set((Array.isArray(data.excluded_uids) ? data.excluded_uids : []).map(String));
  const excludedFolders = new Set((Array.isArray(data.excluded_favlist_folders) ? data.excluded_favlist_folders : []).map(String));
  const uidWeight = Math.max(0, Math.min(100, Number(data.uid_weight ?? 50)));
  const detailLoaded = Array.isArray(data.uid_options) || Array.isArray(data.favlist_folder_options);
  const locked = state.poolConfigLoading || state.poolConfigSaving;

  if (elements.poolConfigWeightSlider) {
    elements.poolConfigWeightSlider.value = String(uidWeight);
    elements.poolConfigWeightSlider.disabled = locked || !detailLoaded;
  }
  updatePoolConfigWeightLabel();

  if (elements.poolConfigUidOptions) {
    elements.poolConfigUidOptions.innerHTML = "";
    const uids = Array.isArray(data.uid_options) ? data.uid_options : [];
    if (!uids.length) {
      const empty = document.createElement("p");
      empty.className = "muted pool-config-empty";
      empty.textContent = t("gatcha.poolEmptyUid");
      elements.poolConfigUidOptions.appendChild(empty);
    } else {
      uids.forEach((owner) => {
        const uid = String(owner.uid || "").trim();
        elements.poolConfigUidOptions.appendChild(renderPoolConfigOption({
          type: "uid",
          id: uid,
          title: owner.name || `UID ${uid}`,
          meta: t("gatcha.poolOptionCount", { count: Number(owner.count || 0) }),
          checked: uid && !excludedUids.has(uid),
        }));
      });
    }
  }

  if (elements.poolConfigFavlistOptions) {
    elements.poolConfigFavlistOptions.innerHTML = "";
    const folders = Array.isArray(data.favlist_folder_options) ? data.favlist_folder_options : [];
    if (!folders.length) {
      const empty = document.createElement("p");
      empty.className = "muted pool-config-empty";
      empty.textContent = t("gatcha.poolEmptyFavlist");
      elements.poolConfigFavlistOptions.appendChild(empty);
    } else {
      folders.forEach((folder) => {
        const id = poolConfigFolderId(folder);
        const title = folder.title || t("favlist.folderWithId", { id });
        const meta = folder.uid
          ? t("gatcha.poolFavlistMeta", { uid: folder.uid, count: Number(folder.count || folder.media_count || 0) })
          : t("gatcha.poolOptionCount", { count: Number(folder.count || folder.media_count || 0) });
        elements.poolConfigFavlistOptions.appendChild(renderPoolConfigOption({
          type: "favlist",
          id,
          title,
          meta,
          checked: id && !excludedFolders.has(id),
        }));
      });
    }
  }

  const hasUidOptions = Boolean(elements.poolConfigUidOptions?.querySelector('input[name="gatcha-pool-uid"]'));
  const hasFavlistOptions = Boolean(elements.poolConfigFavlistOptions?.querySelector('input[name="gatcha-pool-favlist"]'));
  [elements.poolConfigUidSelectAll, elements.poolConfigUidSelectNone].forEach((button) => {
    if (button) button.disabled = locked || !hasUidOptions;
  });
  [elements.poolConfigFavlistSelectAll, elements.poolConfigFavlistSelectNone].forEach((button) => {
    if (button) button.disabled = locked || !hasFavlistOptions;
  });
  if (elements.poolConfigSheetReset) {
    elements.poolConfigSheetReset.disabled = locked || !detailLoaded;
  }
  if (elements.poolConfigSheetSave) {
    elements.poolConfigSheetSave.disabled = locked || !detailLoaded;
    if (state.poolConfigSaving) {
      elements.poolConfigSheetSave.setAttribute("aria-busy", "true");
    } else {
      elements.poolConfigSheetSave.removeAttribute("aria-busy");
    }
    elements.poolConfigSheetSave.textContent = state.poolConfigSaving ? t("gatcha.poolSaving") : t("gatcha.poolSave");
  }
  window.BilikaraCatalogCategories?.syncPoolBalance(elements.poolConfigSheet, t);
}

async function openPoolConfigSheet() {
  if (!elements.poolConfigSheet || state.poolConfigSheetOpen) {
    return;
  }
  retireTransientPlaybackModalForModal();
  state.poolConfigSheetOpen = true;
  remoteModalOpened("poolConfig");
  // Opening and closing retire the replies of an earlier opening.
  state.poolConfigSequence += 1;
  const sequence = state.poolConfigSequence;
  state.poolConfigLoading = true;
  state.poolConfigSaving = false;
  state.poolConfigData = { ...state.data?.gatcha_pool_config };
  elements.poolConfigSheet.classList.remove("hidden");
  elements.poolConfigSheet.setAttribute("aria-hidden", "false");
  window.BilikaraCatalogCategories?.resetScopeView(elements.poolConfigScope);
  renderPoolConfigSheet();
  poolConfigSetMessage(t("gatcha.poolLoading"));
  requestAnimationFrame(() => {
    elements.poolConfigSheet.classList.add("is-open");
  });
  try {
    const loaded = await fetchPoolConfig();
    if (state.poolConfigSequence !== sequence) return;
    state.poolConfigData = loaded;
    poolConfigSetMessage("");
  } catch (error) {
    if (state.poolConfigSequence !== sequence) return;
    poolConfigSetMessage(error.message, true);
  }
  state.poolConfigLoading = false;
  renderPoolConfigSheet();
}

function closePoolConfigSheet() {
  state.poolConfigSheetOpen = false;
  state.poolConfigSequence += 1;
  state.poolConfigLoading = false;
  state.poolConfigSaving = false;
  poolConfigSetMessage("");
  elements.poolConfigSheet?.classList.remove("is-open");
  elements.poolConfigSheet?.setAttribute("aria-hidden", "true");
  window.setTimeout(() => {
    if (state.poolConfigSheetOpen) {
      return;
    }
    elements.poolConfigSheet?.classList.add("hidden");
    remoteModalClosed("poolConfig");
    state.poolConfigData = null;
  }, 280);
}

function setPoolConfigChecked(name, checked) {
  document.querySelectorAll(`input[name="${name}"]`).forEach((input) => {
    input.checked = Boolean(checked);
  });
  window.BilikaraCatalogCategories?.syncPoolBalance(elements.poolConfigSheet, t);
}

function resetPoolConfigControls() {
  if (window.BilikaraCatalogCategories?.resetCatalogScope(elements.poolConfigScope)) {
    poolConfigSetMessage("");
    return;
  }
  if (state.poolConfigData) {
    if (state.poolConfigData.scope) state.poolConfigData.scope = "pool";
    if (elements.poolConfigScope) elements.poolConfigScope.value = "pool";
    state.poolConfigData.excluded_uids = [];
    state.poolConfigData.excluded_favlist_folders = [];
  }
  if (elements.poolConfigWeightSlider) {
    elements.poolConfigWeightSlider.value = "50";
  }
  updatePoolConfigWeightLabel();
  setPoolConfigChecked("gatcha-pool-uid", true);
  setPoolConfigChecked("gatcha-pool-favlist", true);
  poolConfigSetMessage("");
}

function poolConfigExcludedValues(name) {
  const inputs = [...document.querySelectorAll(`input[name="${name}"]`)];
  const shown = new Set(inputs.map((input) => String(input.value || "").trim()));
  const field = name === "gatcha-pool-uid" ? "excluded_uids" : "excluded_favlist_folders";
  const retained = (state.poolConfigData?.[field] || []).filter((value) => !shown.has(String(value)));
  return [...new Set([...retained, ...inputs.filter((input) => !input.checked)
    .map((input) => String(input.value || "").trim()).filter(Boolean)])];
}

async function submitPoolConfigSheet() {
  if (state.poolConfigSaving || state.poolConfigLoading) {
    return;
  }
  const sequence = state.poolConfigSequence;
  const uidWeight = Math.max(0, Math.min(100, Number(elements.poolConfigWeightSlider?.value || 50)));
  const payload = {
    ...(elements.poolConfigScope?.value ? { scope: elements.poolConfigScope.value } : {}),
    uid_weight: uidWeight,
    favlist_weight: 100 - uidWeight,
    excluded_uids: poolConfigExcludedValues("gatcha-pool-uid"),
    excluded_favlist_folders: poolConfigExcludedValues("gatcha-pool-favlist"),
  };
  state.poolConfigData = {
    ...(state.poolConfigData || {}),
    ...payload,
  };
  state.poolConfigSaving = true;
  renderPoolConfigSheet();
  poolConfigSetMessage(t("gatcha.poolSaving"));
  try {
    const saved = await savePoolConfig(payload);
    if (state.poolConfigSequence !== sequence) return;
    state.poolConfigData = saved;
    if (state.data) {
      state.data.gatcha_pool_config = {
        scope: state.poolConfigData.scope,
        uid_weight: state.poolConfigData.uid_weight,
        favlist_weight: state.poolConfigData.favlist_weight,
        excluded_uids: state.poolConfigData.excluded_uids || [],
        excluded_favlist_folders: state.poolConfigData.excluded_favlist_folders || [],
        updated_at: state.poolConfigData.updated_at || 0,
      };
    }
    closePoolConfigSheet();
    elements.poolConfigSheetSave?.removeAttribute("aria-busy");
    poolConfigSetMessage(t("gatcha.poolSaved"));
  } catch (error) {
    if (state.poolConfigSequence === sequence) poolConfigSetMessage(error.message, true);
  } finally {
    if (state.poolConfigSequence === sequence) {
      state.poolConfigSaving = false;
      renderPoolConfigSheet();
    }
  }
}

function openReorderConfirmSheet(intent) {
  if (state.reorderConfirmSaving || !intent?.itemId || !Number.isInteger(intent.targetIndex) || !elements.reorderConfirmSheet) {
    return;
  }

  retireTransientPlaybackModalForModal();

  const title = String(intent.title || "").trim() || t("request.thisSong");
  state.reorderConfirmIntent = {
    itemId: intent.itemId,
    targetIndex: intent.targetIndex,
    queueVersion: intent.queueVersion,
    title,
  };
  state.reorderConfirmSaving = false;
  state.reorderConfirmSheetOpen = true;
  remoteModalOpened("reorderConfirm");
  if (elements.reorderConfirmSheetText) {
    elements.reorderConfirmSheetText.textContent = t("remote.queueOrderMessage", {
      title,
      index: intent.targetIndex + 1,
    });
  }
  if (elements.reorderConfirmSheetConfirm) {
    elements.reorderConfirmSheetConfirm.disabled = false;
    elements.reorderConfirmSheetConfirm.textContent = t("remote.queueOrderConfirm");
  }
  elements.reorderConfirmSheet.classList.remove("hidden");
  elements.reorderConfirmSheet.setAttribute("aria-hidden", "false");
  requestAnimationFrame(() => {
    elements.reorderConfirmSheet.classList.add("is-open");
  });
}

function closeReorderConfirmSheet() {
  state.reorderConfirmSheetOpen = false;
  state.reorderConfirmIntent = null;
  elements.reorderConfirmSheet?.classList.remove("is-open");
  elements.reorderConfirmSheet?.setAttribute("aria-hidden", "true");
  window.setTimeout(() => {
    if (state.reorderConfirmSheetOpen) {
      return;
    }
    elements.reorderConfirmSheet?.classList.add("hidden");
    remoteModalClosed("reorderConfirm");
    if (elements.reorderConfirmSheetText) {
      elements.reorderConfirmSheetText.textContent = "";
    }
    if (elements.reorderConfirmSheetConfirm && !state.reorderConfirmSaving) {
      elements.reorderConfirmSheetConfirm.disabled = false;
      elements.reorderConfirmSheetConfirm.textContent = t("remote.queueOrderConfirm");
    }
  }, 280);
}

async function confirmReorderConfirmSheet() {
  const intent = state.reorderConfirmIntent;
  if (!intent?.itemId || !Number.isInteger(intent.targetIndex) || state.reorderConfirmSaving) {
    return;
  }

  state.reorderConfirmSaving = true;
  if (elements.reorderConfirmSheetConfirm) {
    elements.reorderConfirmSheetConfirm.disabled = true;
    elements.reorderConfirmSheetConfirm.setAttribute("aria-busy", "true");
    elements.reorderConfirmSheetConfirm.textContent = t("remote.queueOrderMoving");
  }

  try {
    applyStateSnapshot(await apiPost("/api/playlist/reorder", {
      item_id: intent.itemId,
      index: intent.targetIndex,
      expected_queue_version: intent.queueVersion,
    }));
    closeReorderConfirmSheet();
    setFormMessage(t("remote.queueOrderUpdated"));
    render();
  } catch (error) {
    // The sheet names a place in an order that is gone; asking again cannot succeed.
    if (error.code === "queue_changed" && state.reorderConfirmIntent === intent) closeReorderConfirmSheet();
    setFormMessage(error.message, true);
  } finally {
    state.reorderConfirmSaving = false;
    if (elements.reorderConfirmSheetConfirm) {
      elements.reorderConfirmSheetConfirm.removeAttribute("aria-busy");
      elements.reorderConfirmSheetConfirm.disabled = false;
      elements.reorderConfirmSheetConfirm.textContent = t("remote.queueOrderConfirm");
    }
  }
}
async function confirmGatchaFavlistSheet() {
  const intent = state.gatchaFavlistIntent;
  if (!intent?.uid) {
    return;
  }
  const messageTarget = intent.messageTarget || "sources-favorites";
  const folderIds = selectedGatchaFavlistFolderIds();
  if (!folderIds.length) {
    setSourceManagementMessage(messageTarget, t("favlist.selectAtLeastOne"), true);
    return;
  }
  if (gatchaSourceBusy()) {
    setSourceManagementMessage(messageTarget, gatchaTaskBusyMessage(), true);
    renderSourceManagementControls();
    return;
  }

  state.gatchaFavlistSaving = true;
  renderSourceManagementControls();
  setSourceManagementLoadingMessage(messageTarget, t("favlist.pullingSelected"));
  (Array.isArray(intent.folders) ? intent.folders : []).forEach(folder => {
    const folderId = String(folder?.id || folder?.folder_id || "").trim();
    if (folderIds.includes(folderId)) window.BilikaraSourceStatus?.rememberSource({ folderId, title: folder?.title });
  });
  closeGatchaFavlistSheet();
  try {
    const result = await pullGatchaFavlist(intent.uid, folderIds, intent.folders || []);
    const message = result?.queued ? t(result.duplicate ? "gatcha.sourceAlreadyQueued" : "gatcha.sourceQueued")
      : t("favlist.pullResult", {folders: result?.matched_folder_count || 0, items: result?.item_count || 0});
    if (!window.BilikaraSourceStatus.showSharingResult(elements.favlistBrowseMessage, message, result, t)) {
      setSourceManagementMessage(messageTarget, message);
    }
    if (state.favlistBrowseData) {
      state.favlistBrowseRenderSignature = "";
      await loadFavlistBrowse({
        folderId: state.favlistBrowseSelectedFolderId,
        query: String(elements.favlistSearchQuery?.value || "").trim(),
        keepQuery: true,
      });
    }
  } catch (error) {
    setSourceManagementMessage(messageTarget, error.message, true);
  } finally {
    state.gatchaFavlistSaving = false;
    renderSourceManagementControls();
  }
}

function renderBindingAccordion() {
  const sections = [
    {
      key: "video",
      button: elements.bindingVideoToggle,
      panel: elements.bindingSheetVideoOptionsWrap,
    },
    {
      key: "audio",
      button: elements.bindingAudioToggle,
      panel: elements.bindingSheetAudioOptionsWrap,
    },
  ];
  sections.forEach(({ key, button, panel }) => {
    if (!button || !panel) {
      return;
    }
    const expanded = Boolean(state.bindingAccordion[key]);
    button.setAttribute("aria-expanded", String(expanded));
    panel.classList.toggle("hidden", !expanded);
    const chosen = [...panel.querySelectorAll("input:checked")].map((input) => `P${input.value}`);
    const value = button.querySelector(".binding-accordion-value");
    if (value) {
      value.textContent = chosen.join(", ") || t("binding.none");
      value.classList.toggle("is-empty", !chosen.length);
    }
  });
}

function renderBindingOption(inputType, name, entry, checked) {
  const label = document.createElement("label");
  label.className = "binding-option";

  const input = document.createElement("input");
  input.type = inputType;
  input.name = name;
  input.value = String(entry.page);
  input.checked = checked;

  const copy = document.createElement("div");
  const title = document.createElement("div");
  title.className = "binding-option-title";
  title.textContent = `P${entry.page} · ${entry.part}`;
  const meta = document.createElement("div");
  meta.className = "binding-option-meta";
  meta.dataset.durationSeconds = String(entry.duration || 0);
  meta.textContent = entry.duration > 0 ? formatPlaybackClockSeconds(entry.duration) : t("player.durationUnknown");
  copy.append(title, meta);
  if (name === "binding-audio-page") globalThis.BilikaraPartSelector?.bindingHint?.(copy, input, entry.audio_source);

  label.append(input, copy);
  return label;
}

function currentBindingSelection() {
  const selectedVideo = elements.bindingSheetVideoOptions.querySelector('input[name="binding-video-page"]:checked');
  const selectedAudioPages = [...elements.bindingSheetAudioOptions.querySelectorAll('input[name="binding-audio-page"]:checked')]
    .map((input) => Number(input.value || 0))
    .filter((page) => page > 0);
  return {
    selectedVideoPage: selectedVideo ? Number(selectedVideo.value || 0) : null,
    selectedAudioPages,
  };
}

async function confirmBindingSheet() {
  const intent = state.bindingIntent;
  if (!intent?.url || state.submitting) {
    return;
  }
  const source = intent.source || "request-form";
  const { selectedVideoPage, selectedAudioPages } = currentBindingSelection();
  if (!selectedVideoPage) {
    setAppMessage(t("binding.selectVideoPart"), true);
    return;
  }
  if (!selectedAudioPages.length) {
    setAppMessage(t("binding.selectAudioPart"), true);
    return;
  }

  state.submitting = true;
  setAppMessage(intent.position === "next" ? t("remote.bindingAddingNext") : t("remote.bindingAddingTail"));

  const button = elements.bindingSheetConfirm;
  // Under its key, the label also follows a language chosen meanwhile.
  const labelKey = button?.dataset.i18n;
  if (button) {
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
    button.dataset.i18n = "search.adding";
    button.textContent = t("search.adding") || "添加中…";
  }

  try {
    const result = await submitAddRequestWithDuplicateConfirm(
      intent.url,
      intent.position || "tail",
      intent.requesterName || selectedRequesterName(),
      {
        selectedVideoPage,
        selectedAudioPages,
      },
    );
    if (result.cancelled) {
      setAppMessage(t("remote.cancelledDuplicate"));
      return;
    }
    applyStateSnapshot(result.data, { forceRender: true });
    closeBindingSheet();
    if (["search", "shared", "local", "categories", "name", "artist", "uids", "favorites"].includes(source)) {
      searchDetailController?.closeFor(intent.url);
    }
    if (intent.clearInput && elements.urlInput.value.trim() === intent.url) {
      elements.urlInput.value = "";
    }
    if (intent.source === "gatcha") {
      clearGatchaCandidate();
    }
    setRequestedMessage(intent.position === "next" ? t("binding.addedNext") : t("binding.addedTail"));
  } catch (error) {
    if (error.code === "manual_binding_required") {
      openBindingSheet(intent, error.payload?.binding);
      return;
    }
    setAppMessage(error.message, true);
  } finally {
    state.submitting = false;
    if (button) {
      button.disabled = false;
      button.dataset.i18n = labelKey;
      button.textContent = t(labelKey);
      button.removeAttribute("aria-busy");
    }
  }
}

async function setRemoteAvOffset(offsetMs) {
  const numeric = Number(offsetMs);
  if (!Number.isFinite(numeric)) {
    return;
  }
  await dispatchRemoteAvDelayAction({ type: "set_effective", effective_delay_ms: Math.max(-5000, Math.min(5000, Math.round(numeric))) });
}

async function dispatchRemoteAvDelayAction(action) {
  if (state.remoteAvDelaySaving) {
    return;
  }
  if (Boolean(globalThis.BilikaraMediaOutput?.handoffHeld?.(state.data))) {
    renderRemoteAvSyncControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
    return;
  }
  // Incoming playback snapshots replace state.data. A bare AV decision has
  // no authoritative revision: apply it only while the captured snapshot is
  // still current (including across restart and song changes).
  const requestedSnapshot = state.data;
  const activeElement = document.activeElement;
  activeElement?.setAttribute?.("aria-busy", "true");
  state.remoteAvDelaySaving = true;
  renderRemoteAvSyncControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
  try {
    const decision = await apiPost(
      "/api/player/av-delay-action",
      action,
      { timeoutMs: avDelayRequestTimeoutMs },
    );
    if (state.data !== requestedSnapshot) return;
    state.data = {
      ...state.data,
      player_settings: {
        ...state.data?.player_settings,
        av_offset_ms: Number(decision?.effective_delay_ms || 0),
        av_delay: decision,
      },
    };
  } catch (error) {
    setFormMessage(remotePlaybackWriteMessage(error), true);
  } finally {
    state.remoteAvDelaySaving = false;
    activeElement?.removeAttribute?.("aria-busy");
    renderRemoteAvSyncControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
  }
}

function clearRemoteVolumeCommitTimer() {
  if (!state.remoteVolumeCommitTimer) {
    return;
  }
  window.clearTimeout(state.remoteVolumeCommitTimer);
  state.remoteVolumeCommitTimer = null;
}

async function commitRemoteVolumeSettings(payload, requestSeq) {
  try {
    const nextData = await apiPost("/api/player/volume", payload);
    if (requestSeq !== state.remoteVolumeSaveSeq) {
      return;
    }
    if (payload.expected_receiver_connection !== undefined) {
      state.remoteLocalVolumePercent = null;
      state.remoteLocalMuted = null;
    }
    applyStateSnapshot(nextData);
    if (payload.expected_receiver_connection !== undefined) {
      renderRemoteVolumeControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
    }
    return true;
  } catch (error) {
    if (requestSeq !== state.remoteVolumeSaveSeq) {
      return;
    }
    state.remoteLocalVolumePercent = null;
    state.remoteLocalMuted = null;
    state.remoteSettingsEchoSuppressUntil = 0;
    setFormMessage(error.message, true);
    renderRemoteVolumeControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
    return false;
  }
}

async function setRemoteVolumeSettings({ volumePercent, isMuted } = {}, options = {}) {
  const volumeControl = globalThis.BilikaraVolumeControl;
  const output = state.data?.media_output;
  if (volumeControl?.networkVolumeUnavailable(output)) return false;
  const receiver = volumeControl?.receiverMode(output);
  const payload = {};
  if (volumePercent !== undefined) {
    const boundedVolumePercent = boundedRemoteVolumePercent(volumePercent);
    if (boundedVolumePercent === null) {
      return;
    }
    payload.volume_percent = receiver ? Math.min(100, boundedVolumePercent) : boundedVolumePercent;
    if (!receiver) payload.expected_item_incarnation_id = state.data?.current_item?.item_incarnation_id || "";
  }
  if (isMuted !== undefined) {
    payload.is_muted = Boolean(isMuted);
  }
  if (!Object.keys(payload).length) {
    return;
  }

  // A mute replaces a volume step that is still waiting to be sent: carry it.
  if (state.remoteVolumeCommitTimer && payload.volume_percent === undefined && state.remoteLocalVolumePercent !== null) {
    payload.volume_percent = state.remoteLocalVolumePercent;
    if (!receiver) payload.expected_item_incarnation_id = state.data?.current_item?.item_incarnation_id || "";
  }
  if (receiver) payload.expected_receiver_connection = volumeControl.receiverConnection(output);
  const requestSeq = markRemoteVolumeWrite(payload);
  renderRemoteVolumeControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
  if (options.debounce) {
    clearRemoteVolumeCommitTimer();
    state.remoteVolumeCommitTimer = window.setTimeout(() => {
      state.remoteVolumeCommitTimer = null;
      commitRemoteVolumeSettings(payload, requestSeq);
    }, remoteVolumeCommitDebounceMs);
    return;
  }

  clearRemoteVolumeCommitTimer();
  return commitRemoteVolumeSettings(payload, requestSeq);
}

function hasLocalSplitMedia(item) {
  return Boolean(
    item
      && item.video_media_url
      && Array.isArray(item.audio_variants)
      && item.audio_variants.some((variant) => (
        variant && String(variant.audio_url || "").trim()
      ))
  );
}

function canRemoteControlPlayer(currentItem, playbackMode) {
  // Yielded to (or paused for) the Pure K room: Remote offers no playback control.
  return Boolean(currentItem && playbackMode === "local" && hasLocalSplitMedia(currentItem))
    && !globalThis.BilikaraMediaOutput?.handoffHeld?.(state.data);
}

function currentPlayerStatus(currentItem, snapshot = state.data) {
  const playerStatus = snapshot?.player_status;
  if (!currentItem || !playerStatus) {
    return null;
  }
  const snapshotGeneration = Number(snapshot?.playback_generation);
  const statusGeneration = Number(playerStatus.playback_generation);
  if (
    !Number.isSafeInteger(snapshotGeneration)
    || snapshotGeneration < 1
    || !Number.isSafeInteger(statusGeneration)
    || statusGeneration !== snapshotGeneration
  ) {
    return null;
  }
  if (String(playerStatus.item_id || "") !== String(currentItem.id || "")) {
    return null;
  }
  return playerStatus;
}

function durationSecondsForItem(item) {
  if (!item) {
    return 0;
  }
  if (localVideo?.isLocal(item)) return Math.round(Number(item.duration_ms || 0) / 1000);
  const selectedDurations = Array.isArray(item.selected_durations) ? item.selected_durations : [];
  const selectedPages = Array.isArray(item.selected_pages) ? item.selected_pages : [];
  const currentPage = Number(item.page || item.video_page || selectedPages[0] || 0);
  const selectedIndex = selectedPages.findIndex((page) => Number(page) === currentPage);
  const selectedDuration = Number(selectedDurations[selectedIndex >= 0 ? selectedIndex : 0] || 0);
  if (selectedDuration > 0) {
    return Math.round(selectedDuration);
  }

  const availableDurations = Array.isArray(item.available_durations) ? item.available_durations : [];
  const availablePages = Array.isArray(item.available_pages) ? item.available_pages : [];
  const availableIndex = availablePages.findIndex((page) => Number(page) === currentPage);
  const availableDuration = Number(availableDurations[availableIndex >= 0 ? availableIndex : 0] || 0);
  return availableDuration > 0 ? Math.round(availableDuration) : 0;
}

function playerStatusUpdatedAt(playerStatus) {
  const updatedAt = Number(playerStatus?.updated_at || 0);
  return Number.isFinite(updatedAt) && updatedAt > 0 ? updatedAt : 0;
}

function clearPlayerControlStatusRefreshTimers() {
  state.playerControlStatusRefreshTimers.forEach((timerId) => {
    window.clearTimeout(timerId);
  });
  state.playerControlStatusRefreshTimers = [];
}

function clearPlayerControlStatusSync(expectedSync = null) {
  if (expectedSync && state.playerControlStatusSync !== expectedSync) {
    return false;
  }
  state.playerControlStatusSync = null;
  clearPlayerControlStatusRefreshTimers();
  return true;
}

function renderAfterPlayerControlStatusSync() {
  const currentItem = state.data?.current_item;
  renderCurrentPlaybackState(currentItem);
  renderPlayerControls(currentItem, frontendPlaybackMode(state.data?.playback_mode));
}

function playerControlStatusSyncPending(currentItem, playerStatus = currentPlayerStatus(currentItem)) {
  const sync = state.playerControlStatusSync;
  if (!sync) {
    return false;
  }
  if (
    !currentItem
    || String(currentItem.id || "") !== sync.itemId
    || state.data?.playback_generation !== sync.playbackGeneration
  ) {
    clearPlayerControlStatusSync();
    return false;
  }
  if (playerStatusUpdatedAt(playerStatus) > sync.updatedAfter) {
    clearPlayerControlStatusSync();
    return false;
  }
  if (Date.now() >= sync.expiresAt) {
    clearPlayerControlStatusSync();
    return false;
  }
  return true;
}

function schedulePlayerControlStatusRefresh() {
  clearPlayerControlStatusRefreshTimers();
  const sync = state.playerControlStatusSync;
  if (!sync) {
    return;
  }
  const timeoutId = window.setTimeout(() => {
    if (state.playerControlStatusSync !== sync) {
      return;
    }
    clearPlayerControlStatusSync(sync);
    renderAfterPlayerControlStatusSync();
  }, Math.max(0, sync.expiresAt - Date.now()));
  state.playerControlStatusRefreshTimers = [timeoutId];
}

function beginPlayerControlStatusSync(currentItem) {
  const itemId = String(currentItem?.id || "").trim();
  if (!itemId) {
    clearPlayerControlStatusSync();
    return;
  }
  const sync = {
    itemId,
    playbackGeneration: state.data?.playback_generation,
    updatedAfter: playerStatusUpdatedAt(currentPlayerStatus(currentItem)),
    expiresAt: Date.now() + playerControlStatusSyncTimeoutMs,
  };
  state.playerControlStatusSync = sync;
  schedulePlayerControlStatusRefresh();
  return sync;
}

function renderPlayerControls(currentItem, playbackMode) {
  playbackSheetGesture?.refresh();
  playbackRestartMenu?.refresh();
  if (!currentItem) {
    state.playerControlsRenderSignature = "__empty__";
    elements.playerControlPanel.classList.remove("hidden");
    for (const button of elements.playerControlPanel.querySelectorAll("button[data-control-action]")) {
      button.disabled = true;
      button.removeAttribute("aria-busy");
    }
    const toggle = elements.playerControlPanel.querySelector('[data-control-action="toggle-play"]');
    if (toggle) {
      toggle.setAttribute("aria-pressed", "false");
      toggle.setAttribute("aria-label", t("remote.play"));
      toggle.setAttribute("title", t("remote.play"));
      toggle.classList.add("is-paused"); toggle.classList.remove("is-playing");
      toggle.querySelector('[data-player-icon="play"]')?.classList.remove("hidden");
      toggle.querySelector('[data-player-icon="pause"]')?.classList.add("hidden");
    }
    if (elements.playbackSheetSeek) { elements.playbackSheetSeek.disabled = true; elements.playbackSheetSeek.removeAttribute("aria-busy"); }
    if (typeof clearRemoteIssueByPrefix === "function") {
      clearRemoteIssueByPrefix("player-control-unsupported");
      clearRemoteIssueByPrefix("player-control-cache-pending");
    }
    return;
  }

  const unsupportedIssueSignature = remotePlayerIssueSignature(
    "player-control-unsupported",
    currentItem,
  );
  const canControl = canRemoteControlPlayer(currentItem, playbackMode);
  const playerStatus = currentPlayerStatus(currentItem);
  const isPaused = playerStatus ? Boolean(playerStatus.is_paused) : true;
  const itemDurationSeconds = durationSecondsForItem(currentItem);
  const reportedDurationSeconds = Number(playerStatus?.duration || 0);
  const durationSeconds = itemDurationSeconds > 0 ? itemDurationSeconds : reportedDurationSeconds;
  const hasKnownDuration = Number.isFinite(durationSeconds) && durationSeconds > 0;
  const controlSignature = JSON.stringify({
    itemId: currentItem.id || "",
    itemIncarnationId: currentItem.item_incarnation_id || "",
    playbackGeneration: state.data?.playback_generation || 0,
    playbackMode,
    canControl,
    hasLocalSplitMedia: hasLocalSplitMedia(currentItem),
    isPaused,
    hasKnownDuration,
    pendingAction: state.playerControlPendingAction || "",
    held: Boolean(globalThis.BilikaraMediaOutput?.handoffHeld?.(state.data)),
  });
  if (controlSignature === state.playerControlsRenderSignature) {
    return;
  }
  state.playerControlsRenderSignature = controlSignature;

  const toggleButton = elements.playerControlPanel.querySelector('[data-control-action="toggle-play"]');

  elements.playerControlPanel.classList.remove("hidden");

  const updateButtons = (panel) => {
    if (!panel) return;
    panel.querySelectorAll("button[data-control-action]").forEach((button) => {
      const action = button.dataset.controlAction || "";
      const isPending = action === state.playerControlPendingAction;
      const disabled = action === "next-track"
        ? Boolean(state.playerControlPendingAction) || Boolean(globalThis.BilikaraMediaOutput?.handoffHeld?.(state.data))
        : !canControl || Boolean(state.playerControlPendingAction);
      button.disabled = disabled;
      button.classList.toggle("is-pending", isPending);
      if (isPending) {
        button.setAttribute("aria-busy", "true");
      } else {
        button.removeAttribute("aria-busy");
      }
    });
  };

  updateButtons(elements.playerControlPanel);

  if (elements.playbackSheetSeek) {
    const seekPending = state.playerControlPendingAction === "seek-absolute";
    elements.playbackSheetSeek.disabled = !canControl
      || !hasKnownDuration
      || Boolean(state.playerControlPendingAction);
    if (seekPending) {
      elements.playbackSheetSeek.setAttribute("aria-busy", "true");
    } else {
      elements.playbackSheetSeek.removeAttribute("aria-busy");
    }
  }

  const updateToggleState = (btn) => {
    if (!btn) return;
    const label = isPaused ? t("remote.play") : t("remote.pause");
    btn.setAttribute("aria-label", label);
    btn.setAttribute("title", label);
    btn.setAttribute("aria-pressed", String(!isPaused));
    btn.querySelector('[data-player-icon="play"]')?.classList.toggle("hidden", !isPaused);
    btn.querySelector('[data-player-icon="pause"]')?.classList.toggle("hidden", isPaused);
    btn.classList.toggle("is-paused", isPaused);
    btn.classList.toggle("is-playing", !isPaused);
  };

  updateToggleState(toggleButton);
  playbackRestartMenu?.refresh();

  if (playbackMode !== "local") {
    if (typeof clearRemoteIssueByPrefix === "function") {
      clearRemoteIssueByPrefix("player-control-cache-pending");
    }
    if (typeof reportRemoteIssue === "function") {
      clearRemoteIssueByPrefix("player-control-unsupported", unsupportedIssueSignature);
      reportRemoteIssue(unsupportedIssueSignature, t("remote.controlUnsupported"));
    }
    return;
  }
  if (!hasLocalSplitMedia(currentItem)) {
    if (typeof clearRemoteIssueByPrefix === "function") {
      clearRemoteIssueByPrefix("player-control-unsupported");
    }
    return;
  }
  if (typeof clearRemoteIssueByPrefix === "function") {
    clearRemoteIssueByPrefix("player-control-unsupported");
    clearRemoteIssueByPrefix("player-control-cache-pending");
  }
}

function renderListHeader(playlist, history) {
  // Reordering has nothing to act on while no song is waiting. The button may
  // hold the keyboard when someone else empties the queue; the tab below takes it.
  if (!playlist.length && elements.resortPlaylistButton && document.activeElement === elements.resortPlaylistButton) {
    elements.queueViewButton?.focus({ preventScroll: true });
  }
  if (elements.resortPlaylistButton && !state.resortingPlaylist) {
    elements.resortPlaylistButton.disabled = !playlist.length;
  }
  const isHistoryView = state.listView === "history";
  const displayCount = (key, shown) => {
    const limit = state.data?.public_list_limits?.[key];
    return Number.isSafeInteger(limit?.total) && limit.total > shown && limit.shown === shown
      ? `${shown}/${limit.total}` : shown;
  };
  const showStats = isHistoryView && state.data?.capabilities?.stats === true;
  const playlistCount = displayCount("playlist", playlist.length);
  const historyCount = displayCount("history", history.length);
  const signature = JSON.stringify({
    language: state.language,
    view: state.listView,
    playlistLength: playlistCount,
    historyLength: historyCount,
    showStats,
  });
  if (signature === state.listHeaderRenderSignature) {
    return;
  }
  state.listHeaderRenderSignature = signature;

  elements.listTag.textContent = isHistoryView ? t("history.tag") : t("list.tag");
  setTextContent(elements.listTitleText, isHistoryView ? "history.title" : "list.title");
  setTextContent(
    elements.listCount,
    isHistoryView ? "history.count" : "list.count",
    { count: isHistoryView ? historyCount : playlistCount },
  );

  elements.queueViewButton.classList.toggle("active", !isHistoryView);
  elements.queueViewButton.setAttribute("aria-selected", String(!isHistoryView));
  elements.historyViewButton.classList.toggle("active", isHistoryView);
  elements.historyViewButton.setAttribute("aria-selected", String(isHistoryView));
  elements.resortPlaylistButton?.classList.toggle("hidden", isHistoryView);
  document.getElementById("history-stats-button")?.classList.toggle("hidden", !showStats);
  // The App's Remote WebView cannot download files; it exports only through its
  // own save bridge (LAN Hosts only).
  elements.historyExportButton?.classList.toggle("hidden", !isHistoryView ||
    (/\bbilikaraRemoteMode\/1\b/.test(navigator.userAgent) || typeof window.BilikaraRemoteMode?.postMessage === "function")
      && !window.BilikaraRemoteModeExport);
  setTextContent(elements.queueViewButton, "list.title");
  setTextContent(elements.historyViewButton, "history.title");
}

function syncListView() {
  const isHistoryView = state.listView === "history";
  elements.queueList.classList.toggle("hidden", isHistoryView);
  elements.historyList.classList.toggle("hidden", !isHistoryView);
}

function isRequesterAway(requesterName, requesterUserId) {
  const entries = Array.isArray(state.data?.session_user_entries) ? state.data.session_user_entries : [];
  if (!entries.length) {
    return false;
  }
  if (typeof requesterUserId === "string" && requesterUserId) {
    return entries.some((entry) => entry.id === requesterUserId && entry.away);
  }
  const name = String(requesterName || "").trim();
  return Boolean(name && entries.some((entry) => entry.name === name && entry.away));
}

function queueRenderSignatureForItem(item, index) {
  const requester = String(item?.requester_name || "");
  const entries = Array.isArray(state.data?.session_user_entries) ? state.data.session_user_entries : [];
  const requesterId = typeof item?.requester_user_id === "string" ? item.requester_user_id : "";
  const away = Boolean(
    requesterId
      ? entries.some((entry) => entry.id === requesterId && entry.away)
      : item?.requester_user_id === undefined
        && requester.trim()
        && entries.some((entry) => entry.name === requester.trim() && entry.away)
  );
  return {
    index,
    id: String(item?.id || ""),
    incarnation: String(item?.item_incarnation_id || ""),
    title: String(item?.display_title || ""),
    requester,
    away,
    cacheStatus: String(item?.cache_status || ""),
  };
}

function createQueueEmptyNode() {
  const node = document.createElement("div");
  node.className = "queue-empty";
  const keys = state.data?.current_item
    ? ["list.emptyWithCurrentTitle", "list.emptyWithCurrentHint"]
    : ["list.emptyTitle", "list.emptyHint"];
  for (const key of keys) {
    const paragraph = document.createElement("p");
    paragraph.textContent = t(key);
    node.appendChild(paragraph);
  }
  return node;
}

function renderQueue(playlist) {
  const items = Array.isArray(playlist) ? playlist : [];
  const signature = JSON.stringify({
    language: state.language,
    hasCurrentItem: Boolean(state.data?.current_item),
    playlist: items.map(queueRenderSignatureForItem),
  });
  if (signature === state.queueRenderSignature) {
    renderQueueCacheStatus(items);
    return;
  }
  state.queueRenderSignature = signature;

  elements.queueList.replaceChildren();
  if (!items.length) {
    elements.queueList.appendChild(createQueueEmptyNode());
    return;
  }

  items.forEach((item, index) => {
    const node = elements.queueItemTemplate.content.firstElementChild.cloneNode(true);
    applyStaticI18n(node);
    node.dataset.id = String(item.id || "");
    node.querySelector(".queue-badge-label").textContent = String(index + 1);
    node.querySelector(".queue-title").textContent = item.display_title;
    const requesterNode = node.querySelector(".queue-requester");
    const requesterAway = isRequesterAway(item.requester_name, item.requester_user_id);
    renderListRequester(requesterNode, item.requester_name, item.requester_user_id);
    if (requesterNode) {
      const baseText = requesterBadgeText(item.requester_name);
      const nextText = baseText && requesterAway ? `${baseText} · ${t("session.away")}` : baseText;
      if (requesterNode.textContent !== nextText) {
        requesterNode.textContent = nextText;
      }
      requesterNode.classList.toggle("hidden", !nextText);
    }
    node.classList.toggle("is-requester-away", requesterAway);
    syncQueueItemCacheStatus(node, item);
    elements.queueList.appendChild(node);
  });
}

function renderQueueCacheStatus(playlist) {
  const items = Array.isArray(playlist) ? playlist : [];
  const itemsById = new Map(items.map((item) => [String(item.id || ""), item]));
  elements.queueList.querySelectorAll(".queue-item").forEach((node) => {
    const item = itemsById.get(String(node.dataset.id || ""));
    if (item) {
      syncQueueItemCacheStatus(node, item);
    }
  });
}

function syncQueueItemCacheStatus(node, item) {
  if (!node || !item) {
    return;
  }
  const noteNode = node.querySelector(".queue-note");
  const noteText = queueNoteText(item);
  node.classList.toggle("is-local-transfer", Boolean(item.local_video?.transferring && noteText));
  if (noteNode && noteNode.textContent !== noteText) {
    noteNode.textContent = noteText;
  }
  noteNode?.classList.toggle("hidden", !noteText);
  node.querySelector(".queue-main")?.classList.toggle("is-compact", !noteText);

  const stateNode = node.querySelector(".queue-state");
  const shown = state.localPreparation?.item(item) || item;
  const stateText = queueStateLabel(shown);
  if (stateNode && stateNode.textContent !== stateText) {
    stateNode.textContent = stateText;
  }
  stateNode?.classList.toggle("is-preparing", localVideo?.isLocal(shown)
    && shown.cache_status === "downloading" && !shown.cache_progress);
  node.classList.toggle("ready", item.cache_status === "ready");
  // The mark and the reason of the Host. Other states show their words only.
  const failed = item.cache_status === "failed", order = node.querySelector(".queue-order");
  node.classList.toggle("failed", failed);
  if (failed) order.dataset.cacheState = "failed";
  else delete order.dataset.cacheState;

  syncQueueItemRetryButton(node, item);
}

function queueNoteText(item) {
  const local = globalThis.BilikaraLocalVideos?.status(item, t);
  if (local) return local;
  if (!item) {
    return "";
  }
  if (item.cache_status === "ready") {
    return "";
  }
  // The state stands beside the title; only a reason needs a line of its own.
  if (localVideo?.isLocal(item)) return item.cache_status === "failed" || localVideo.behind(item, state.data) ? localVideo.cacheText(item, t, state.data) : "";
  if (item.cache_status === "downloading") {
    return cacheDownloadTotalSizeLabel(item);
  }
  const message = String(item.cache_message || "").trim();
  if (!message) {
    return item.cache_status === "failed" ? t("cache.failed") : "";
  }
  const localizedMessage = localizedCacheMessage(message, item.cache_status);
  if (localizedMessage === t("cache.ready")) {
    return "";
  }
  return localizedMessage;
}

function queueStateLabel(item) {
  if (item.cache_status === "ready") {
    return t("status.ready");
  }
  if (item.cache_status === "downloading") {
    const progressPercent = cacheProgressPercentForItem(item);
    if (progressPercent !== null) {
      return `${progressPercent}%`;
    }
    return t(localVideo?.isLocal(item) ? "localVideo.cache.rowPreparing" : "status.rowCaching");
  }
  if (item.cache_status === "failed") {
    return t("status.failed");
  }
  if (item.cache_status === "queued") {
    return t("status.queued");
  }
  return t(localVideo?.isLocal(item) ? "localVideo.cache.rowPending" : "status.pendingCache");
}

function shouldShowRetryButton(item) {
  if (item?.local_video) return item.cache_status === "failed" && item.local_video.reason !== "unsupported";
  if (!item) return false;
  const itemId = String(item.id || "");
  if (!itemId) return false;
  if (item.cache_status === "ready") {
    delete state.retryActivityById[itemId];
    return false;
  }
  if (item.cache_status === "failed") {
    delete state.retryActivityById[itemId];
    return true;
  }
  const tracks = item.cache_download_tracks;
  if (item.cache_status !== "downloading" || (
    Array.isArray(tracks) && tracks.length > 0
    && tracks.every(track => track?.phase === "validating" || track?.phase === "ready")
  )) {
    delete state.retryActivityById[itemId];
    return false;
  }
  const now = Date.now() / 1000;
  const lastActivity = Number(item.cache_activity_at || 0);
  const cacheSizeBytes = Number(item.cache_size_bytes || 0);
  const cacheProgress = Number(item.cache_progress || 0);
  const cacheMessage = String(item.cache_message || "");
  const previous = state.retryActivityById[itemId];

  const hasFreshActivity = !previous
    || lastActivity > Number(previous.lastActivity || 0)
    || cacheSizeBytes > Number(previous.cacheSizeBytes || 0)
    || cacheProgress > Number(previous.cacheProgress || 0)
    || (!lastActivity && cacheMessage !== String(previous.cacheMessage || ""));

  const observedAt = hasFreshActivity ? now : Number(previous?.observedAt || 0);

  state.retryActivityById[itemId] = {
    observedAt,
    lastActivity,
    cacheSizeBytes,
    cacheProgress,
    cacheMessage,
  };

  if (observedAt <= 0) return false;
  const deadline = observedAt + 5;
  if (now >= deadline) return true;
  // An idle download produces no SSE progress frames. Wake once at the
  // earliest pending deadline and recheck the latest accepted snapshot.
  if (!state.retryButtonTimer || deadline < state.retryButtonDeadline) {
    window.clearTimeout(state.retryButtonTimer);
    state.retryButtonDeadline = deadline;
    state.retryButtonTimer = window.setTimeout(() => {
      state.retryButtonTimer = null;
      syncCurrentCacheState(state.data?.current_item);
      renderQueueCacheStatus(state.data?.playlist);
    }, Math.ceil((deadline - now) * 1000));
  }
  return false;
}

function syncQueueItemRetryButton(node, item) {
  if (!node || !item) return;
  const retryBtn = node.querySelector(".queue-retry-button");
  if (retryBtn) {
    const visible = shouldShowRetryButton(item);
    retryBtn.classList.toggle("hidden", !visible);
    localVideo?.retryLabel(retryBtn, item, t);
  }
}

function syncCurrentCacheState(current) {
  if (!elements.currentCacheState) return;
  if (!current) {
    const textNode = elements.currentCacheState.querySelector(".cache-state-text");
    if (textNode) textNode.textContent = "";
    else elements.currentCacheState.textContent = "";
    const retryBtn = elements.currentCacheState.querySelector("#current-cache-retry");
    if (retryBtn) {
      retryBtn.classList.add("hidden");
      delete retryBtn.dataset.id;
      delete retryBtn.dataset.itemIncarnationId;
    }
    elements.currentCacheState.classList.add("hidden");
    elements.currentCacheState.classList.remove("ready", "failed", "is-preparing");
    return;
  }

  elements.currentCacheState.classList.toggle("ready", current.cache_status === "ready");
  elements.currentCacheState.classList.toggle("failed", current.cache_status === "failed");

  const shown = state.localPreparation?.item(current) || current;
  const label = currentCacheStateLabel(shown);
  elements.currentCacheState.classList.toggle("is-preparing", localVideo?.isLocal(shown)
    && shown.cache_status === "downloading" && !shown.cache_progress);
  const textNode = elements.currentCacheState.querySelector(".cache-state-text");
  if (textNode) {
    if (textNode.textContent !== label) {
      textNode.textContent = label;
      textNode.title = label;
    }
  } else {
    elements.currentCacheState.textContent = label;
  }

  const retryBtn = elements.currentCacheState.querySelector("#current-cache-retry");
  let showRetry = false;
  if (retryBtn) {
    showRetry = shouldShowRetryButton(current);
    retryBtn.classList.toggle("hidden", !showRetry);
    localVideo?.retryLabel(retryBtn, current, t);
    if (showRetry) {
      retryBtn.dataset.id = current.id;
      retryBtn.dataset.itemIncarnationId = current.item_incarnation_id;
    } else {
      delete retryBtn.dataset.id;
      delete retryBtn.dataset.itemIncarnationId;
    }
  }
  const ready = current.cache_status === "ready";
  elements.currentCacheState.classList.toggle("hidden", ready || (!label && !showRetry));
  syncPlaybackMetadataFieldVisibility();
  elements.currentCacheState.setAttribute("aria-hidden", String(ready));
}



function currentCacheStateLabel(item) {
  const local = globalThis.BilikaraLocalVideos?.status(item, t);
  if (local) {
    const progress = cacheProgressPercentForItem(item);
    return progress === null ? local : local + " · " + progress + "%";
  }
  if (!item) {
    return "";
  }
  if (item.cache_status === "ready") {
    return "";
  }
  if (localVideo?.isLocal(item)) return localVideo.cacheText(item, t, state.data);
  if (item.cache_status === "downloading") {
    const progressLabel = cacheDownloadTotalProgressLabel(item);
    if (progressLabel) {
      return progressLabel;
    }
    const message = localizedCacheMessage(item.cache_message, item.cache_status);
    if (message) {
      return message;
    }
    const size = Number(item.cache_size_bytes || 0);
    return size > 0 ? t("status.cachingWithSize", { size: formatBytes(size) }) : t("status.caching");
  }
  return queueStateLabel(item);
}

function cacheProgressPercentForItem(item) {
  if (!item || item.cache_status !== "downloading") {
    return null;
  }
  const totalBytes = Number(item.cache_download_total_bytes || 0);
  const currentBytes = Number(item.cache_download_current_bytes || 0);
  if (totalBytes > 0) {
    return Math.max(0, Math.min(99, Math.round((currentBytes / totalBytes) * 100)));
  }
  const cacheProgress = Number(item.cache_progress || 0);
  if (cacheProgress > 0 && cacheProgress < 100) {
    return Math.max(0, Math.min(99, Math.round(cacheProgress)));
  }
  return null;
}

function cacheDownloadTotalSizeLabel(item) {
  const totalBytes = Number(item?.cache_download_total_bytes || 0);
  const currentBytes = Number(item?.cache_download_current_bytes || 0);
  if (totalBytes > 0) {
    return `${formatBytes(Math.min(currentBytes, totalBytes))} / ${formatBytes(totalBytes)}`;
  }
  if (currentBytes > 0) {
    return t("status.cachingWithSize", { size: formatBytes(currentBytes) });
  }
  return "";
}

function cacheDownloadTotalProgressLabel(item) {
  const sizeLabel = cacheDownloadTotalSizeLabel(item);
  const progressPercent = cacheProgressPercentForItem(item);
  if (sizeLabel && progressPercent !== null) {
    return `${sizeLabel} · ${progressPercent}%`;
  }
  if (progressPercent !== null) {
    return `${t("status.caching")} ${progressPercent}%`;
  }
  return sizeLabel;
}

function formatPlaybackClockSeconds(seconds) {
  const normalizedSeconds = Math.max(0, Math.floor(Number(seconds || 0)));
  const hours = Math.floor(normalizedSeconds / 3600);
  const minutes = Math.floor((normalizedSeconds % 3600) / 60);
  const restSeconds = normalizedSeconds % 60;
  if (hours > 0) {
    return `${hours}:${String(minutes).padStart(2, "0")}:${String(restSeconds).padStart(2, "0")}`;
  }
  return `${minutes}:${String(restSeconds).padStart(2, "0")}`;
}

function playbackProgressRatio(currentSeconds, durationSeconds) {
  const current = Number(currentSeconds);
  const duration = Number(durationSeconds);
  if (!Number.isFinite(current) || !Number.isFinite(duration) || !(duration > 0)) {
    return 0;
  }
  return Math.max(0, Math.min(1, current / duration));
}

function paintPlaybackClockSurfaces() {
  const { currentSeconds, durationSeconds } = currentPlaybackClockSeconds();
  const hasKnownDuration = Number.isFinite(durationSeconds) && durationSeconds > 0;
  const currentText = hasKnownDuration ? formatPlaybackClockSeconds(currentSeconds) : "";
  const durationText = hasKnownDuration ? formatPlaybackClockSeconds(durationSeconds) : "";
  const dockText = hasKnownDuration
    ? `${currentText} / ${durationText}`
    : "";
  const ratio = hasKnownDuration ? playbackProgressRatio(currentSeconds, durationSeconds) : 0;

  if (elements.playbackDockClock) {
    if (elements.playbackDockClock.textContent !== dockText) {
      elements.playbackDockClock.textContent = dockText;
    }
    elements.playbackDockClock.classList.toggle("hidden", !hasKnownDuration);
  }
  if (
    !state.playbackSheetSeekScrubbing
    && elements.playbackSheetCurrentTime
    && elements.playbackSheetCurrentTime.textContent !== currentText
  ) {
    elements.playbackSheetCurrentTime.textContent = currentText;
  }
  if (elements.playbackSheetDuration && elements.playbackSheetDuration.textContent !== durationText) {
    elements.playbackSheetDuration.textContent = durationText;
  }
  elements.playbackSheetClock
    ?.closest(".player-progress-unit")
    ?.classList.toggle("is-unknown-duration", !hasKnownDuration);

  if (elements.playbackDockProgress) {
    elements.playbackDockProgress.style.transform = `scaleX(${ratio})`;
    elements.playbackDockProgress.classList.toggle("has-progress", hasKnownDuration);
  }
  if (elements.playbackSheetSeek) {
    const max = hasKnownDuration ? durationSeconds : 1;
    const value = hasKnownDuration
      ? Math.max(0, Math.min(durationSeconds, currentSeconds))
      : 0;
    if (elements.playbackSheetSeek.max !== String(max)) {
      elements.playbackSheetSeek.max = String(max);
    }
    if (!state.playbackSheetSeekScrubbing) {
      if (elements.playbackSheetSeek.value !== String(value)) {
        elements.playbackSheetSeek.value = String(value);
      }
      setRangeFillPercent(elements.playbackSheetSeek, ratio * 100);
      if (hasKnownDuration) {
        if (elements.playbackSheetSeek.getAttribute("aria-valuetext") !== dockText) {
          elements.playbackSheetSeek.setAttribute("aria-valuetext", dockText);
        }
      } else {
        elements.playbackSheetSeek.removeAttribute("aria-valuetext");
      }
    }
  }
}

function paintPlaybackSheetSeekPreview(targetSeconds) {
  const durationSeconds = Number(elements.playbackSheetSeek?.max || 0);
  if (!elements.playbackSheetSeek || !(durationSeconds > 0)) {
    return;
  }
  const target = Math.max(0, Math.min(durationSeconds, Number(targetSeconds || 0)));
  const currentText = formatPlaybackClockSeconds(target);
  const durationText = formatPlaybackClockSeconds(durationSeconds);
  setRangeFillPercent(elements.playbackSheetSeek, playbackProgressRatio(target, durationSeconds) * 100);
  if (elements.playbackSheetCurrentTime) {
    elements.playbackSheetCurrentTime.textContent = currentText;
  }
  if (elements.playbackSheetDuration) {
    elements.playbackSheetDuration.textContent = durationText;
  }
  elements.playbackSheetSeek.setAttribute("aria-valuetext", `${currentText} / ${durationText}`);
}

function clearCurrentPlaybackClock({ paint = true } = {}) {
  if (state.currentPlaybackClockTimer) {
    window.clearInterval(state.currentPlaybackClockTimer);
    state.currentPlaybackClockTimer = null;
  }
  state.currentPlaybackClockSignature = "";
  state.currentPlaybackClockBaseSeconds = 0;
  state.currentPlaybackClockDurationSeconds = 0;
  state.currentPlaybackClockStartedAt = 0;
  state.currentPlaybackClockPaused = true;
  state.playbackSheetSeekScrubbing = false;
  if (paint) {
    paintPlaybackClockSurfaces();
  }
}

function paintCurrentPlaybackClock() {
  paintPlaybackClockSurfaces();
  try {
    maybeUpdateRemoteRatingPrompt(state.data?.current_item);
  } catch (error) {
    console.warn("Rating prompt update failed:", error);
  }
}

function renderCurrentPlaybackState(current) {
  if (!current || current.cache_status !== "ready") {
    if (
      state.playerControlStatusSync
      && (!current || String(current.id || "") !== state.playerControlStatusSync.itemId)
    ) {
      clearPlayerControlStatusSync();
    }
    clearCurrentPlaybackClock();
    syncCurrentCacheState(current);
    return;
  }

  const playerStatus = currentPlayerStatus(current);
  const itemDurationSeconds = durationSecondsForItem(current);
  const reportedDurationSeconds = Number(playerStatus?.duration || 0);
  const durationSeconds = itemDurationSeconds > 0 ? itemDurationSeconds : reportedDurationSeconds;
  const reportedCurrentSeconds = Number(playerStatus?.current_time);
  const currentSeconds = Number.isFinite(reportedCurrentSeconds)
    ? Math.max(0, reportedCurrentSeconds)
    : 0;
  const isPaused = playerStatus ? Boolean(playerStatus.is_paused) : true;
  const waitingForHostStatus = playerControlStatusSyncPending(current, playerStatus);
  const connectionFrozen = Boolean(
    state.remoteConnectionPhase && state.remoteConnectionPhase !== "connected",
  );
  if (!playerStatus || !Number.isFinite(durationSeconds) || !(durationSeconds > 0)) {
    clearCurrentPlaybackClock();
    syncCurrentCacheState(current);
    return;
  }

  const signature = [
    state.data?.playback_generation || 0,
    current.id || "",
    current.item_incarnation_id || "",
    Math.round(currentSeconds),
    Math.round(durationSeconds),
    isPaused ? "paused" : "playing",
    waitingForHostStatus ? "host-sync" : "live",
    connectionFrozen ? "disconnected" : "connected",
  ].join("|");
  if (signature !== state.currentPlaybackClockSignature) {
    state.currentPlaybackClockSignature = signature;
    state.currentPlaybackClockBaseSeconds = currentSeconds;
    state.currentPlaybackClockDurationSeconds = durationSeconds;
    state.currentPlaybackClockStartedAt = Date.now();
    state.currentPlaybackClockPaused = waitingForHostStatus || isPaused || connectionFrozen;
  }

  paintCurrentPlaybackClock();
  if (waitingForHostStatus || isPaused || connectionFrozen) {
    if (state.currentPlaybackClockTimer) {
      window.clearInterval(state.currentPlaybackClockTimer);
      state.currentPlaybackClockTimer = null;
    }
    return;
  }
  if (!state.currentPlaybackClockTimer) {
    state.currentPlaybackClockTimer = window.setInterval(paintCurrentPlaybackClock, 1000);
  }
}

function freezeCurrentPlaybackClock() {
  const { currentSeconds, durationSeconds } = currentPlaybackClockSeconds();
  if (!(durationSeconds > 0)) {
    return;
  }
  if (state.currentPlaybackClockTimer) {
    window.clearInterval(state.currentPlaybackClockTimer);
    state.currentPlaybackClockTimer = null;
  }
  state.currentPlaybackClockSignature = "";
  state.currentPlaybackClockBaseSeconds = currentSeconds;
  state.currentPlaybackClockDurationSeconds = durationSeconds;
  state.currentPlaybackClockStartedAt = Date.now();
  state.currentPlaybackClockPaused = true;
  paintCurrentPlaybackClock();
}

function formatBytes(value) {
  const bytes = Number(value || 0);
  if (bytes <= 0) {
    return "0 MB";
  }
  const units = ["B", "KB", "MB", "GB", "TB"];
  let size = bytes;
  let unitIndex = 0;
  while (size >= 1024 && unitIndex < units.length - 1) {
    size /= 1024;
    unitIndex += 1;
  }
  const fractionDigits = size >= 100 || unitIndex === 0 ? 0 : 1;
  return `${size.toFixed(fractionDigits)} ${units[unitIndex]}`;
}

function renderHistory(history) {
  const signature = JSON.stringify({
    language: state.language,
    history: history || [],
    localVideos: Boolean(globalThis.BilikaraLocalVideos?.current),
  });
  if (signature === state.historyRenderSignature) {
    return;
  }
  state.historyRenderSignature = signature;

  // Every row is rebuilt; a keyboard user stays on the same action.
  const focused = document.documentElement.dataset.remoteInputModality === "keyboard"
    && elements.historyList.contains(document.activeElement) ? document.activeElement : null;
  elements.historyList.replaceChildren();

  if (!history.length) {
    const emptyNode = document.createElement("div");
    emptyNode.className = "queue-empty";
    const title = document.createElement("p");
    title.textContent = t("history.emptyTitle");
    const hint = document.createElement("p");
    hint.textContent = t("history.emptyHint");
    emptyNode.append(title, hint);
    elements.historyList.appendChild(emptyNode);
    return;
  }

  history.forEach((entry) => {
    const node = elements.historyItemTemplate.content.firstElementChild.cloneNode(true);
    applyStaticI18n(node);
    node.querySelector(".history-title").textContent = entry.display_title;
    const requesterNode = node.querySelector(".history-requester");
    renderListRequester(requesterNode, entry.requester_name);
    node.querySelector(".history-time").textContent = formatHistoryTime(entry.requested_at);
    const local = globalThis.BilikaraLocalVideos?.current && entry.local_video;
    node.querySelector(".history-count").textContent = (local ? t("localVideo.tab") + " · " : "")
      + t("history.requestCount", { count: entry.request_count });
    node.querySelectorAll("button").forEach((button) => {
      // The resolved link names the part that was sung, so a song with several
      // parts offers that one first again, as on the Host.
      button.localVideo = local;
      button.dataset.url = local ? entry.key : entry.resolved_url || entry.original_url || "";
    });
    // A video that cannot be asked for here stays in the records only.
    if (!local && localVideo?.isLocal(entry)) node.querySelector(".history-actions-wrap").remove();
    else if (state.openHistoryMenuId === (local ? entry.key : entry.resolved_url || entry.original_url || "")) {
      const menu = node.querySelector(".menu-content");
      if (menu) {
        menu.classList.remove("hidden");
        menu.classList.add("no-animate");
        menu.parentElement.querySelector('[data-action="toggle-menu"]')?.setAttribute("aria-expanded", "true");
      }
    }
    elements.historyList.appendChild(node);
    const openMenu = node.querySelector(".media-row-actions:not(.hidden)");
    if (openMenu) window.BilikaraMediaList?.trackActions(openMenu, true);
  });
  if (focused?.dataset.action) {
    [...elements.historyList.querySelectorAll("button[data-action]")]
      .find((button) => button.dataset.url === focused.dataset.url && button.dataset.action === focused.dataset.action)
      ?.focus({ preventScroll: true });
  }
}

function formatHistoryTime(timestamp) {
  if (!timestamp) {
    return t("history.justNow");
  }
  const time = new Date(timestamp * 1000);
  return time.toLocaleString(activeLocale(), {
    // The year only when it is not this one, so an old entry never reads as recent.
    ...(time.getFullYear() === new Date().getFullYear() ? {} : { year: "numeric" }),
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

async function submitRequest(position) {
  if (window.BilikaraLocalVideos?.current?.selected) return window.BilikaraLocalVideos.current.quick(position);
  const url = elements.urlInput.value.trim();
  const requesterName = selectedRequesterName();
  if (!url) {
    setFormMessage(t("request.urlRequired"), true);
    return;
  }
  if (!requesterName) {
    setFormMessage(t("session.requireRequester"), true);
    return;
  }

  const button = position === "next"
    ? elements.addNextButton
    : elements.requestForm?.querySelector('button[type="submit"]');
  if (button?.disabled) return;
  setFormMessage(position === "next" ? t("remote.addingNext") : t("remote.addingTail"));
  // Under its key, the label also follows a language chosen meanwhile.
  const labelKey = button?.dataset.i18n;
  if (button) {
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
    button.dataset.i18n = "search.adding";
    button.textContent = t("search.adding") || "添加中…";
  }

  const release = await requestTurn();
  state.submitting = true;
  try {
    const result = await submitAddRequestWithDuplicateConfirm(url, position, requesterName);
    if (result.cancelled) {
      setFormMessage(t("remote.cancelledDuplicate"));
      return;
    }
    applyStateSnapshot(result.data, { forceRender: true });
    // A link pasted while this one was being read stays in the field.
    if (elements.urlInput.value.trim() === url) elements.urlInput.value = "";
    setRequestedMessage(position === "next" ? t("request.addedNext") : t("request.addedTail"));
  } catch (error) {
    if (error.code === "manual_binding_required") {
      openBindingSheet(
        {
          url,
          position,
          requesterName,
          clearInput: true,
          source: "request-form",
        },
        error.payload?.binding,
      );
      return;
    }
    setFormMessage(error.message, true);
  } finally {
    state.submitting = false;
    release();
    if (button) {
      button.disabled = false;
      button.dataset.i18n = labelKey;
      button.textContent = t(labelKey);
      button.removeAttribute("aria-busy");
    }
  }
}

async function handleAddByHistory(url, position) {
  const requesterName = selectedRequesterName();
  if (!url) {
    return;
  }
  if (!requesterName) {
    setFormMessage(t("session.requireRequester"), true);
    return;
  }

  setFormMessage(position === "next" ? t("remote.historyAddingNext") : t("history.addingFromHistory"));
  const release = await requestTurn();
  state.submitting = true;
  try {
    const result = await submitAddRequestWithDuplicateConfirm(url, position, requesterName);
    if (result.cancelled) {
      setFormMessage(t("remote.cancelledDuplicate"));
      return;
    }
    applyStateSnapshot(result.data, { forceRender: true });
    setRequestedMessage(position === "next" ? t("history.addedNext") : t("history.addedTail"));
  } catch (error) {
    if (error.code === "manual_binding_required") {
      openBindingSheet(
        {
          url,
          position,
          requesterName,
          clearInput: false,
          source: "history",
        },
        error.payload?.binding,
      );
      return;
    }
    setFormMessage(error.message, true);
  } finally {
    state.submitting = false;
    release();
  }
}

async function resortPlaylistByCycle() {
  if (state.resortingPlaylist) {
    return;
  }
  state.resortingPlaylist = true;
  const button = elements.resortPlaylistButton;
  if (button) {
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
  }
  try {
    applyStateSnapshot(await apiPost("/api/playlist/resort"), { forceRender: true });
    setFormMessage(t("list.resorted"));
  } finally {
    state.resortingPlaylist = false;
    if (button) {
      // The queue may have emptied meanwhile.
      button.disabled = !state.data?.playlist?.length;
      button.removeAttribute("aria-busy");
    }
  }
}

async function addByUrl(url, position = "tail", source = "search") {
  const requesterName = selectedRequesterName();
  if (!url) {
    return false;
  }
  if (!requesterName) {
    setAppMessage(t("session.requireRequester"), true);
    return false;
  }

  setAppMessage(t("remote.addingSelected"));
  const release = await requestTurn();
  state.submitting = true;
  try {
    const result = await submitAddRequestWithDuplicateConfirm(url, position, requesterName);
    if (result.cancelled) {
      setAppMessage(t("remote.cancelledDuplicate"));
      return false;
    }
    applyStateSnapshot(result.data, { forceRender: true });
    if (source === "gatcha") {
      clearGatchaCandidate();
    }
    setRequestedMessage(t("request.success"));
    return true;
  } catch (error) {
    if (error.code === "manual_binding_required") {
      openBindingSheet(
        {
          url,
          position,
          requesterName,
          clearInput: false,
          source,
        },
        error.payload?.binding,
      );
      return false;
    }
    setAppMessage(error.message, true);
    return false;
  } finally {
    state.submitting = false;
    release();
  }
}

// Reading a video takes seconds. Another song asked for meanwhile waits for its
// turn, also behind an open part selection; it is never dropped without a word.
async function requestTurn() {
  const previous = state.requestTail;
  let release;
  state.requestTail = new Promise((resolve) => { release = resolve; });
  await previous;
  while (state.submitting || state.bindingSheetOpen) {
    await new Promise((resolve) => window.setTimeout(resolve, 100));
  }
  return release;
}

async function confirmGatchaCandidate() {
  const button = elements.gatchaConfirmButton;
  if (!button || button.disabled || state.gatchaRequestBusy || state.gatchaDrawBusy || !state.gatchaCandidate?.url) {
    return false;
  }

  const previousText = button.textContent;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  button.textContent = t("search.adding");
  state.gatchaRequestBusy = true;
  renderGatchaView();
  try {
    await addByUrl(String(state.gatchaCandidate.url), "tail", "gatcha");
    return true;
  } finally {
    button.disabled = false;
    button.removeAttribute("aria-busy");
    button.textContent = previousText;
    state.gatchaRequestBusy = false;
    renderGatchaView();
  }
}

function remotePlayerIssueSignature(kind, currentItem, playbackGeneration = state.data?.playback_generation) {
  return [
    String(kind || "").trim(),
    String(currentItem?.id || "").trim(),
    String(currentItem?.item_incarnation_id || "").trim(),
    String(playbackGeneration ?? "").trim(),
  ].join(":");
}

async function sendPlayerControl(action, controlValue = 0) {
  const currentItem = state.data?.current_item;
  const playbackMode = frontendPlaybackMode(state.data?.playback_mode);
  const expectedPlaybackGeneration = state.data?.playback_generation;
  const numericControlValue = Number(controlValue);
  if (
    !currentItem
    || !canRemoteControlPlayer(currentItem, playbackMode)
    || !Number.isSafeInteger(expectedPlaybackGeneration)
    || expectedPlaybackGeneration < 1
    || Boolean(state.playerControlPendingAction)
    || (
      action === "seek-absolute"
      && (!Number.isFinite(numericControlValue) || numericControlValue < 0)
    )
  ) {
    return;
  }

  const issueSignature = remotePlayerIssueSignature(
    `player-command:${action}`,
    currentItem,
    expectedPlaybackGeneration,
  );
  // Worded when the reply arrives: the language can change meanwhile.
  const messageKey = action === "toggle-play"
    ? "remote.controlSentToggle"
    : action === "seek-absolute"
      ? "remote.controlSentSeek"
      : numericControlValue > 0
        ? "remote.controlSentForward"
        : "remote.controlSentBack";

  let controlSync = null;
  try {
    state.playerControlPendingAction = action;
    controlSync = beginPlayerControlStatusSync(currentItem);
    renderCurrentPlaybackState(currentItem);
    renderPlayerControls(currentItem, playbackMode);
    const payload = {
      action,
      item_id: currentItem.id,
      delta_seconds: action === "seek-relative" ? numericControlValue : 0,
      playback_generation: expectedPlaybackGeneration,
    };
    if (action === "seek-absolute") {
      payload.target_seconds = Math.round(numericControlValue);
    }
    const outcome = await apiPostExactStateCommand("/api/player/control", payload);
    if (outcome.commandApplied) {
      if (typeof clearRemoteIssue === "function") {
        clearRemoteIssue(issueSignature);
      }
      setFormMessage(t(messageKey));
    } else {
      clearPlayerControlStatusSync(controlSync);
      renderAfterPlayerControlStatusSync();
      if (typeof reportRemoteIssue === "function") {
        reportRemoteIssue(issueSignature, t("remote.controlRejected"));
      }
    }
  } catch (error) {
    clearPlayerControlStatusSync(controlSync);
    if (window.BilikaraCastRecovery?.offer(error)) {
      renderAfterPlayerControlStatusSync();
    } else {
      setFormMessage(error.message, true);
      if (typeof reportRemoteIssue === "function") {
        reportRemoteIssue(issueSignature, error.message || t("remote.controlCommandFailed"));
      }
    }
  }
  state.playerControlPendingAction = "";
  renderPlayerControls(state.data?.current_item, frontendPlaybackMode(state.data?.playback_mode));
}

async function sendPlayerNext() {
  const currentItem = state.data?.current_item;
  if (!currentItem || Boolean(globalThis.BilikaraMediaOutput?.handoffHeld?.(state.data))) {
    return;
  }
  // The second tap of a double tap was meant for the song that has just left.
  if (performance.now() - Number(state.playerNextAppliedAt || -Infinity) < 600) return;
  const expectedPlaybackGeneration = state.data.playback_generation;
  if (!Number.isSafeInteger(expectedPlaybackGeneration) || expectedPlaybackGeneration < 1) {
    return;
  }
  const issueSignature = remotePlayerIssueSignature(
    "player-command:next-track",
    currentItem,
    expectedPlaybackGeneration,
  );
  try {
    state.playerControlPendingAction = "next-track";
    renderPlayerControls(state.data?.current_item, frontendPlaybackMode(state.data?.playback_mode));
    const outcome = await apiPostExactStateCommand("/api/player/next", {
      playback_generation: expectedPlaybackGeneration,
    });
    if (outcome.commandApplied) {
      state.playerNextAppliedAt = performance.now();
      if (typeof clearRemoteIssue === "function") {
        clearRemoteIssue(issueSignature);
      }
      setFormMessage(t("remote.nextSent"));
    } else if (typeof reportRemoteIssue === "function") {
      reportRemoteIssue(issueSignature, t("remote.controlRejected"));
    }
  } catch (error) {
    if (!window.BilikaraCastRecovery?.offer(error)) {
      setFormMessage(error.message, true);
      if (typeof reportRemoteIssue === "function") {
        reportRemoteIssue(issueSignature, error.message || t("remote.controlCommandFailed"));
      }
    }
  }
  state.playerControlPendingAction = "";
  renderPlayerControls(state.data?.current_item, frontendPlaybackMode(state.data?.playback_mode));
}

function flushClientPendingRatings() {
  // Flush any pending auto-ratings before disconnecting so songs that
  // crossed the threshold but never got a deferred flush (e.g. the last
  // song in the session) still get their auto score=5 submitted.
  try {
    flushAllPendingAutoRatings();
  } catch (error) {
    console.warn("Failed to flush pending auto-ratings on disconnect:", error);
  }
}

function disconnectClient() {
  flushClientPendingRatings();
  clearStateFallbackTimer();
  closeEventStream();
  if (window.BilikaraRemoteTransport?.mode === "internet") {
    window.BilikaraRemoteTransport.disconnect();
    return;
  }
  if (state.disconnectSent) {
    return;
  }
  state.disconnectSent = true;
  const body = JSON.stringify({ client_id: state.clientId });
  if (navigator.sendBeacon) {
    navigator.sendBeacon("/api/client/disconnect", new Blob([body], { type: "application/json" }));
    return;
  }
  fetch("/api/client/disconnect", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body,
    keepalive: true,
  }).catch(() => {});
}

elements.remoteRequestViewButtons?.forEach((button) => {
  button.addEventListener("click", () => {
    activateRemoteRequestView(button.dataset.remoteRequestView, {
      focusSecondary: button.dataset.remoteRequestView !== "quick",
    });
  });
  button.addEventListener("keydown", handleRemoteRequestTabKeydown);
});

elements.remoteRequestSecondaryBack?.addEventListener("click", () => {
  collapseRemoteRequestSecondaryNavigation();
});

elements.remoteSearchModeButtons?.forEach((button) => {
  button.addEventListener("click", () => {
    activateRemoteSearchMode(button.dataset.remoteSearchMode);
  });
  button.addEventListener("keydown", handleRemoteSearchModeTabKeydown);
});

elements.remoteDiscoverModeButtons?.forEach((button) => {
  button.addEventListener("click", () => {
    activateRemoteDiscoverMode(button.dataset.remoteDiscoverMode);
  });
  button.addEventListener("keydown", handleRemoteDiscoverModeTabKeydown);
});

elements.remoteSourcesModeButtons?.forEach((button) => {
  button.addEventListener("click", () => {
    activateRemoteSourcesMode(button.dataset.remoteSourcesMode);
  });
  button.addEventListener("keydown", handleRemoteSourcesModeTabKeydown);
});

elements.requestForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  await submitRequest("tail");
});

async function handleLocalSearchSubmit(event) {
  event.preventDefault();
  if (window.BilikaraLocalVideos?.current) return window.BilikaraLocalVideos.current.search();
  if (localLibrarySearch.loading) return;
  const query = String(elements.searchQuery.value || "").trim();
  if (!query) {
    hideSearchResults();
    setSearchMessage("");
    setAppMessage(t("search.keywordRequired"), true);
    return;
  }

  localLibrarySearch.loading = true;
  elements.searchButton.disabled = true;
  elements.searchButton.setAttribute("aria-busy", "true");
  setSearchMessage(t("search.localSearching"));
  const waiting = active => globalThis.BilikaraBrowseSearch?.wait(elements.searchResults, active);
  waiting(elements.searchResults.classList.contains("hidden"));
  try {
    localLibrarySearch.query = query;
    localLibrarySearch.seq += 1;
    const data = await searchGatchaCache(query).finally(() => waiting(false));
    localLibrarySearch.data = data;
    const items = data.items;
    localLibrarySearch.loading = false;
    renderSearchResults(items);
    setSearchMessage(items.length ? "" : t("search.localNotFound"));
  } catch (error) {
    localLibrarySearch.data = null;
    renderSearchResultItems(elements.searchResults, [], t("search.loadFailed"));
    setSearchMessage("");
    setAppMessage(error.message, true);
  } finally {
    localLibrarySearch.loading = false;
    elements.searchButton.disabled = false;
    elements.searchButton.removeAttribute("aria-busy");
  }
}
elements.searchForm.addEventListener("submit", handleLocalSearchSubmit);
// The same request again, wherever a list could not be read.
window.BilikaraBrowseSearch.bindRetry(document.querySelector(".request-panel"), () => {
  const view = state.remoteRequestView;
  if (view === "discover") {
    if (state.remoteDiscoverMode === "categories") return loadCategoryBrowse();
    const { letter, query, tag, locale } = d1BrowseModeState(state.remoteDiscoverMode);
    return loadD1Browse({ letter, query, tag, locale });
  }
  if (view === "sources") {
    return state.remoteSourcesMode === "favorites"
      ? loadFavlistBrowse({ query: elements.favlistSearchQuery?.value || "", keepQuery: true })
      : loadFollowBrowse({ query: elements.sourcesFollowSearchQuery?.value || "", keepQuery: true });
  }
  if (state.remoteSearchMode !== "local") return executeCanonicalBilikaraSearch(canonicalBilikaraSearch.submitted);
  elements.searchQuery.value = localLibrarySearch.query || elements.searchQuery.value;
  return handleLocalSearchSubmit({ preventDefault() {} });
});

elements.searchResults.addEventListener("click", async (event) => {
  if (openSearchResultDetail(event, elements.searchResults, "local")) {
    return;
  }
  const button = event.target.closest("button[data-url]");
  if (!button || button.disabled) {
    return;
  }
  const originalText = button.textContent;
  const wasDisabled = button.disabled;
  const language = state.language;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  button.textContent = t("search.adding") || "添加中…";
  try {
    await addByUrl(String(button.dataset.url || ""), "tail", "search");
  } finally {
    button.disabled = wasDisabled;
    button.removeAttribute("aria-busy");
    button.textContent = originalText;
    if (state.language !== language) localizeLocalSearchResults();
  }
});

elements.favlistGrid?.addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-folder-id]");
  if (!button) {
    return;
  }
  const folderId = String(button.dataset.folderId || "").trim();
  if (!folderId) {
    return;
  }
  state.favlistBrowseSelectedFolderId = folderId;
  if (elements.favlistSearchQuery) {
    elements.favlistSearchQuery.value = "";
  }
  await loadFavlistBrowse({ folderId, query: "" });
});

elements.favlistBrowseBack?.addEventListener("click", () => {
  state.favlistBrowseSeq += 1;
  state.favlistBrowseLoading = false;
  state.favlistBrowseSelectedFolderId = "";
  if (elements.favlistSearchQuery) {
    elements.favlistSearchQuery.value = "";
  }
  state.favlistBrowseRenderSignature = "";
  renderFavlistBrowse();
});

elements.favlistSearchForm?.addEventListener("submit", async (event) => {
  event.preventDefault();
  const query = String(elements.favlistSearchQuery?.value || "").trim();
  await loadFavlistBrowse({
    folderId: state.favlistBrowseSelectedFolderId,
    query,
    keepQuery: true,
  });
});

elements.favlistSongResults?.addEventListener("click", async (event) => {
  if (openSearchResultDetail(event, elements.favlistSongResults, "favorites")) {
    return;
  }
  const target = event.target.closest(".search-result-item[data-url], button[data-url]");
  if (!target || !elements.favlistSongResults.contains(target)) {
    return;
  }
  const button = target.closest("button[data-url]");
  if (button && button.disabled) {
    return;
  }
  const url = String(target.dataset.url || button?.dataset.url || "").trim();
  if (!url) {
    return;
  }
  let originalText = "";
  let wasDisabled = false;
  if (button) {
    originalText = button.textContent;
    wasDisabled = button.disabled;
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
    button.textContent = t("search.adding") || "添加中…";
  }
  try {
    await addByUrl(url, "tail", "favorites");
  } finally {
    if (button) {
      button.disabled = wasDisabled;
      button.removeAttribute("aria-busy");
      button.textContent = originalText;
    }
  }
});

elements.remoteRequestDiscoverPanel?.addEventListener("submit", (event) => {
  const categoryForm = event.target.closest("[data-category-browse-search]");
  if (categoryForm && elements.remoteRequestDiscoverPanel.contains(categoryForm)) {
    event.preventDefault();
    const input = categoryForm.querySelector("[data-category-browse-query]");
    loadCategoryBrowse({
      query: input?.value || "",
      append: false,
    });
    return;
  }
  const form = event.target.closest("[data-d1-browse-search]");
  if (!form || !elements.remoteRequestDiscoverPanel.contains(form)) {
    return;
  }
  event.preventDefault();
  const kind = form.closest("[data-remote-discover-panel]")?.dataset.remoteDiscoverPanel === "artist"
    ? "artist"
    : "name";
  const mode = d1BrowseModeState(kind);
  const input = form.querySelector("[data-d1-browse-query]");
  if (!mode.letter) {
    if (input) {
      input.value = "";
    }
    mode.query = "";
    mode.tag = "";
    mode.locale = "";
    mode.data = null;
    mode.error = "";
    renderD1BrowseView(kind);
    return;
  }
  if (mode.tag) {
    loadD1Browse({
      kind,
      letter: mode.letter,
      query: input?.value || "",
      tag: mode.tag,
      locale: mode.locale,
    });
    return;
  }
  loadD1Browse({
    kind,
    letter: mode.letter,
    query: input?.value || "",
    tag: "",
    locale: "",
  });
});

elements.remoteRequestDiscoverPanel?.addEventListener("click", async (event) => {
  const categoryBackButton = event.target.closest("[data-category-browse-back]");
  if (categoryBackButton && elements.remoteRequestDiscoverPanel.contains(categoryBackButton)) {
    state.categoryBrowseSeq += 1;
    state.categoryBrowseLoading = false;
    state.categoryBrowseSelectedId = "";
    state.categoryBrowseQuery = "";
    state.categoryBrowseItems = [];
    state.categoryBrowseOffset = 0;
    state.categoryBrowseHasMore = false;
    state.categoryBrowseError = "";
    renderCategoryBrowseView();
    return;
  }
  const categoryButton = event.target.closest("[data-category-id]");
  if (categoryButton && elements.remoteRequestDiscoverPanel.contains(categoryButton)) {
    loadCategoryBrowse({
      categoryId: categoryButton.dataset.categoryId || "",
      query: "",
      append: false,
    });
    return;
  }
  const backButton = event.target.closest("[data-d1-browse-back]");
  if (backButton && elements.remoteRequestDiscoverPanel.contains(backButton)) {
    const kind = backButton.closest("[data-remote-discover-panel]")?.dataset.remoteDiscoverPanel === "artist"
      ? "artist"
      : "name";
    const mode = d1BrowseModeState(kind);
    const list = mode.tagList;
    if (mode.tag && list?.letter === mode.letter) {
      // Not a new question: the list this name was chosen from is still there.
      mode.seq += 1;
      mode.tag = "";
      mode.locale = "";
      mode.query = list.query;
      mode.data = list.data;
      mode.loading = false;
      mode.error = "";
      renderD1BrowseView(kind);
    } else if (mode.tag) {
      loadD1Browse({
        kind,
        letter: mode.letter,
        query: "",
        tag: "",
        locale: "",
      });
    } else if (mode.letter) {
      mode.seq += 1;
      mode.letter = "";
      mode.tag = "";
      mode.locale = "";
      mode.query = "";
      mode.data = null;
      mode.loading = false;
      mode.error = "";
      renderD1BrowseView(kind);
    }
    return;
  }
  const letterButton = event.target.closest("[data-letter]");
  if (letterButton && elements.remoteRequestDiscoverPanel.contains(letterButton)) {
    const kind = letterButton.closest("[data-remote-discover-panel]")?.dataset.remoteDiscoverPanel === "artist"
      ? "artist"
      : "name";
    loadD1Browse({
      kind,
      letter: letterButton.dataset.letter || "",
      query: "",
      tag: "",
      locale: "",
    });
    return;
  }
  const tagButton = event.target.closest("[data-tag]");
  if (tagButton && elements.remoteRequestDiscoverPanel.contains(tagButton)) {
    const kind = tagButton.closest("[data-remote-discover-panel]")?.dataset.remoteDiscoverPanel === "artist"
      ? "artist"
      : "name";
    const mode = d1BrowseModeState(kind);
    loadD1Browse({
      kind,
      letter: mode.letter,
      query: "",
      tag: tagButton.dataset.tag || "",
      locale: tagButton.dataset.locale || "",
    });
    return;
  }
  const ownerPanel = event.target.closest("[data-remote-discover-panel]");
  if (!ownerPanel || !elements.remoteRequestDiscoverPanel.contains(ownerPanel)) {
    return;
  }
  const owner = normalizeRemoteDiscoverMode(ownerPanel.dataset.remoteDiscoverPanel, "");
  if (openSearchResultDetail(event, ownerPanel, owner)) {
    return;
  }
  const target = event.target.closest(".search-result-item[data-url], button[data-url]");
  if (!target || !ownerPanel.contains(target)) {
    return;
  }
  const button = target.closest("button[data-url]");
  if (button && button.disabled) {
    return;
  }
  const url = String(target.dataset.url || button?.dataset.url || "").trim();
  if (!url) {
    return;
  }
  let originalText = "";
  let wasDisabled = false;
  if (button) {
    originalText = button.textContent;
    wasDisabled = button.disabled;
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
    button.textContent = t("search.adding") || "添加中…";
  }
  try {
    await addByUrl(url, "tail", owner);
  } finally {
    if (button) {
      button.disabled = wasDisabled;
      button.removeAttribute("aria-busy");
      button.textContent = originalText;
    }
  }
});

elements.sharedSearchQuery?.addEventListener("input", () => {
  canonicalBilikaraSearch.query = String(elements.sharedSearchQuery?.value || "");
});

elements.sharedSearchForm?.addEventListener("submit", async (event) => {
  event.preventDefault();
  await executeCanonicalBilikaraSearch(elements.sharedSearchQuery?.value);
});

elements.sharedSearchResults?.addEventListener("click", async (event) => {
  if (openSearchResultDetail(event, elements.sharedSearchResults, "shared")) {
    return;
  }
  const button = event.target.closest("button[data-url]");
  if (!button || button.disabled) {
    return;
  }
  const originalText = button.textContent;
  const wasDisabled = button.disabled;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  button.textContent = t("search.adding") || "添加中…";
  try {
    await addByUrl(String(button.dataset.url || ""), "tail", "shared");
  } finally {
    button.disabled = wasDisabled;
    button.removeAttribute("aria-busy");
    button.textContent = originalText;
  }
});

elements.sourcesFollowUidForm?.addEventListener("submit", async (event) => {
  event.preventDefault();
  await addGatchaUidFromInput(elements.sourcesFollowUidInput, { messageTarget: "sources-follow" });
});

elements.sourcesFollowGrid?.addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-uid]");
  if (!button) {
    return;
  }
  const uid = String(button.dataset.uid || "").trim();
  if (!uid) {
    return;
  }
  state.followBrowseSelectedUid = uid;
  if (elements.sourcesFollowSearchQuery) {
    elements.sourcesFollowSearchQuery.value = "";
  }
  await loadFollowBrowse({ uid, query: "" });
});

elements.sourcesFollowBack?.addEventListener("click", () => {
  state.followBrowseSeq += 1;
  state.followBrowseLoading = false;
  state.followBrowseSelectedUid = "";
  if (elements.sourcesFollowSearchQuery) {
    elements.sourcesFollowSearchQuery.value = "";
  }
  state.sourcesFollowBrowseRenderSignature = "";
  renderSourcesFollowBrowse();
});

elements.sourcesFollowSearchForm?.addEventListener("submit", async (event) => {
  event.preventDefault();
  const query = String(elements.sourcesFollowSearchQuery?.value || "").trim();
  await loadFollowBrowse({
    uid: state.followBrowseSelectedUid,
    query,
    keepQuery: true,
  });
});

elements.sourcesFollowResults?.addEventListener("click", async (event) => {
  if (openSearchResultDetail(event, elements.sourcesFollowResults, "uids")) {
    return;
  }
  const target = event.target.closest(".search-result-item[data-url], button[data-url]");
  if (!target || !elements.sourcesFollowResults.contains(target)) {
    return;
  }
  const button = target.closest("button[data-url]");
  if (button && button.disabled) {
    return;
  }
  const url = String(target.dataset.url || button?.dataset.url || "").trim();
  if (!url) {
    return;
  }
  let originalText = "";
  let wasDisabled = false;
  if (button) {
    originalText = button.textContent;
    wasDisabled = button.disabled;
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
    button.textContent = t("search.adding") || "添加中…";
  }
  try {
    await addByUrl(url, "tail", "uids");
  } finally {
    if (button) {
      button.disabled = wasDisabled;
      button.removeAttribute("aria-busy");
      button.textContent = originalText;
    }
  }
});

elements.addNextButton.addEventListener("click", async () => {
  await submitRequest("next");
});

elements.resortPlaylistButton?.addEventListener("click", async () => {
  try {
    await resortPlaylistByCycle();
  } catch (error) {
    setFormMessage(error.message, true);
  }
});

elements.languageSwitch?.addEventListener("click", (event) => {
  const button = event.target.closest("button[data-language]");
  if (!button) {
    return;
  }
  setLanguage(button.dataset.language);
});

elements.themeSwitch?.addEventListener("click", (event) => {
  const button = event.target.closest("button[data-theme]");
  if (!button) {
    return;
  }
  applyTheme(button.dataset.theme);
});

// Android scopes this bridge to the scanned origin. The server platform
// marker describes the machine hosting the page, not this Remote device.
// Back, in the App and in a browser: the top layer first, then one level up.
function closeTopRemoteLayer() {
  const focused = document.activeElement || document.body;
  const dialog = focused.closest("dialog[open]") || document.querySelector("dialog[open]");
  // A modal owns Back even if a sheet behind it also handles Escape.
  if (dialog) {
    if (dialog.querySelector(".info-trigger-wrap.is-visible") && closeRemoteContextualInfo()) return true;
    if (dialog === elements.historyExportDialog) closeHistoryExportDialog();
    else if (dialog.dispatchEvent(new Event("cancel", {cancelable:true}))) dialog.close();
    return true;
  }
  // Registration has no dismiss action. Offer the native exit confirmation
  // instead of trapping Back or abandoning an identity draft immediately.
  if (remoteIdentityModalIsOpen() && !state.remoteIdentity.registered ||
    document.querySelector(".internet-remote-join-overlay:not(.hidden)")) return "confirm-exit";
  const escape = new KeyboardEvent("keydown", {key:"Escape", bubbles:true, cancelable:true});
  if (!focused.dispatchEvent(escape)) return true;
  if (state.openQueueMenuId || state.openHistoryMenuId) { closeOpenMenus(); return true; }
  const up = remoteLevelsUp()[0];
  up?.click();
  return Boolean(up);
}
// The page's own Back controls that are shown, the deepest first.
function remoteLevelsUp() {
  return ["#local-video-back", '.request-panel :is([data-category-browse-back], [data-d1-browse-back])', "#sources-follow-back", "#favlist-browse-back", "#remote-request-secondary-back"]
    .flatMap(selector => [...document.querySelectorAll(selector)]).filter(button => button.getClientRects().length);
}
function openRemoteLevels() {
  if (remoteIdentityModalIsOpen() && !state.remoteIdentity.registered
    || document.querySelector(".internet-remote-join-overlay:not(.hidden)")) return 0;
  const names = state.remoteRequestView === "discover" && state.remoteDiscoverMode !== "categories" ? d1BrowseModeState(state.remoteDiscoverMode) : null;
  return openRemoteModalLayers().filter(layer => !layer.closing?.()).length
    + Number(Boolean(state.remoteMenuOpen)) + Number(Boolean(state.openQueueMenuId || state.openHistoryMenuId))
    + remoteLevelsUp().length + Number(Boolean(names?.letter && names.tag))
    + Number(Boolean(document.querySelector(".ktv-scan-view[popover]")));
}

const modeExit = document.getElementById("remote-mode-exit");
const modeBridge = window.BilikaraRemoteMode;
if (modeExit && typeof modeBridge?.postMessage === "function" &&
    document.documentElement.dataset.webviewMode !== "legacy" &&
    !/(?:Chrome|Chromium)\/83\./.test(navigator.userAgent)) {
  const notifyMode = action => modeBridge.postMessage(JSON.stringify({action}));
  window.bilikaraRemoteBack = closeTopRemoteLayer;
  modeExit.addEventListener("click", () => notifyMode("exit-remote-mode"));
  document.getElementById("remote-identity-mode-exit")
    ?.addEventListener("click", () => notifyMode("exit-remote-mode"));
  // The identity is fetched asynchronously; its render applies this flag.
  state.remoteModeExitAvailable = true;
  const showModeExit = () => {
    modeExit.hidden = false;
    try { notifyMode("hello"); } catch { modeExit.hidden = true; }
  };
  showModeExit();
  window.addEventListener("pageshow", showModeExit);
}

elements.menuReconnect?.addEventListener("click", reconnectRemote);
elements.issueReconnect?.addEventListener("click", reconnectRemote);
const leaveRoomButton = document.getElementById("remote-menu-leave");
if (window.BilikaraRemoteTransport?.leaveBrowserRoom && leaveRoomButton) {
  leaveRoomButton.hidden = false;
  leaveRoomButton.addEventListener("click", async () => {
    if (leaveRoomButton.disabled) return;
    leaveRoomButton.disabled = true;
    leaveRoomButton.setAttribute("aria-busy", "true");
    window.BilikaraPlayStats?.dispose();
    try {
      await window.BilikaraRemoteTransport.leaveBrowserRoom();
    } finally {
      leaveRoomButton.disabled = false;
      leaveRoomButton.removeAttribute("aria-busy");
    }
  });
}
const lanRescanButton = document.getElementById("remote-issue-rescan");
// Browser room re-entry. A secure page (the public HTTPS room, localhost)
// scans live with the shared camera decoder; plain-HTTP LAN pages cannot open
// a camera, so the same sheet offers the system camera capture and the photo
// library. The App hands rescanning to its Host, whose scanner is live.
const rescanDialog = document.getElementById("remote-rescan-dialog");
const rescanStatus = document.getElementById("remote-rescan-status");
const rescanLive = () => window.isSecureContext && typeof navigator.mediaDevices?.getUserMedia === "function";
// round: one opening of the sheet. ticket: the current camera/photo task.
// idleKey: the message to restore when a task is cancelled (camera failure,
// missing camera API, or nothing).
let rescanScanner = null, rescanRound = 0, rescanTicket = 0, rescanCameraFailed = false, rescanOpener = null;
let rescanIdleKey = "", rescanIdleError = false;
function rescanMessage(key, isError = false) {
  if (key) rescanStatus.dataset.i18n = key;
  else delete rescanStatus.dataset.i18n;
  rescanStatus.classList.toggle("is-error", Boolean(key && isError));
  setTextContent(rescanStatus, key || "");
  if (!key) rescanStatus.textContent = "";
}
function rescanError(error) {
  if (!rescanDialog.open || error?.name === "AbortError") return;
  const key = error?.copyKey || `ktv.error.${error?.code || "qr_read"}`;
  if (["camera_permission", "camera_secure"].includes(error?.code)) {
    rescanCameraFailed = true;
    rescanIdleKey = key;
    rescanIdleError = true;
  }
  rescanMessage(key, true);
}
// A photo decode owns both controls. Opening the camera owns only its own
// control, so the library stays usable while a permission prompt is pending.
async function rescanAcquire(control, work, pendingKey, exclusive = true) {
  if (!control || control.disabled || !rescanDialog.open) return;
  const ticket = ++rescanTicket;
  if (exclusive) rescanScanner.setDisabled(true);
  else control.disabled = true;
  control.setAttribute("aria-busy", "true");
  rescanMessage(pendingKey);
  try {
    await work();
  } catch (error) {
    if (ticket === rescanTicket) rescanError(error);
  } finally {
    if (ticket === rescanTicket || !rescanDialog.open) {
      rescanScanner.setDisabled(false);
      control.removeAttribute("aria-busy");
    } else if (!exclusive) {
      // A newer action (for example a photo) took over; release only this control.
      control.removeAttribute("aria-busy");
      if (!rescanScanner.gallery.hasAttribute("aria-busy")) control.disabled = false;
    }
  }
}
function startRescanCamera() {
  const capture = rescanScanner.capture;
  if (!rescanLive() || rescanCameraFailed) {
    // No live camera here: the capture control opens the system camera.
    rescanScanner.captureInput.value = "";
    rescanScanner.captureInput.click();
    return;
  }
  void rescanAcquire(capture, async () => {
    await rescanScanner.camera();
    if (rescanDialog.open && !rescanScanner.video.hidden) rescanMessage("remote.rescanAim");
  }, "remote.rescanStarting", false);
}
function enterScannedRoom(raw, round) {
  // A late decode from a closed or replaced sheet never navigates.
  if (round !== rescanRound || !rescanDialog.open) return;
  const result = window.BilikaraKtvScanner.classifyRemoteTarget(raw);
  if (!result.target) throw Object.assign(new Error(), {copyKey:`remoteMode.${result.kind}`});
  window.BilikaraRemoteTransport?.forgetRoom?.();
  closeRescan();
  // A new invitation on the same public path must start a new document.
  if (new URL(result.target).pathname === location.pathname && new URL(result.target).origin === location.origin) {
    remoteBack?.stop();
    history.replaceState(null, "", result.target);
    location.reload();
  } else location.assign(result.target);
}
function ensureRescanScanner() {
  if (rescanScanner) return rescanScanner;
  rescanScanner = window.BilikaraKtvScanner.surface({
    root: document.getElementById("remote-rescan-view"), prefix: "remote-rescan", translate: t,
    onDecode: raw => {
      try { enterScannedRoom(raw, rescanRound); } catch (error) { rescanError(error); }
    },
    onError: rescanError,
    onCamera: startRescanCamera,
    onFile: (file, input) => void rescanAcquire(input === rescanScanner.captureInput ? rescanScanner.capture : rescanScanner.gallery,
      () => rescanScanner.file(file), "remote.photoReading").finally(() => { input.value = ""; }),
  });
  return rescanScanner;
}
function rescanRemote(event) {
  if (state.remoteModeExitAvailable && modeBridge) {
    modeBridge.postMessage(JSON.stringify({action:"rescan-remote-mode"}));
    return;
  }
  if (!rescanDialog || rescanDialog.open) return;
  ensureRescanScanner();
  rescanRound++;
  rescanOpener = event?.target instanceof Element ? event.target
    : document.querySelector(".internet-remote-join-overlay:not(.hidden) [data-browser-rescan]") || lanRescanButton;
  rescanCameraFailed = false;
  // Only a plain-HTTP page gets the LAN explanation; a secure page without a
  // camera API says live scanning is unavailable in this browser.
  document.getElementById("remote-rescan-info-wrap").hidden = window.isSecureContext;
  rescanIdleKey = window.isSecureContext && !rescanLive() ? "remote.rescanUnavailable" : "";
  rescanIdleError = false;
  rescanMessage(rescanIdleKey);
  setRemoteMenuOpen(false);
  retireTransientPlaybackModalForModal();
  rescanDialog.showModal();
  remoteModalOpened("rescan");
  document.getElementById("remote-rescan-close").focus({preventScroll:true});
  if (rescanLive()) startRescanCamera();
}
function stopRescanCamera() {
  rescanTicket++;
  if (!rescanScanner) return;
  rescanScanner.stop();
  rescanScanner.setDisabled(false);
  for (const control of [rescanScanner.capture, rescanScanner.gallery]) control.removeAttribute("aria-busy");
}
window.addEventListener("remote-rescan", rescanRemote);
lanRescanButton?.addEventListener("click", rescanRemote);
// Release the camera and finish this round before the dialog's asynchronous
// close event; a later close event of an older round must not touch a new one.
function closeRescan() {
  stopRescanCamera();
  if (!rescanDialog.open) return;
  rescanRound++;
  rescanDialog.close();
}
// The original room came back (Internet ready, or a LAN snapshot after a
// failure): the recovered connection wins and a pending scan is abandoned.
function closeRescanForRecovery() {
  if (rescanDialog?.open) closeRescan();
}
document.getElementById("remote-rescan-close")?.addEventListener("click", closeRescan);
if (rescanDialog) window.BilikaraExportGuard.bindBackdropDismiss(rescanDialog, () => true, closeRescan);
rescanDialog?.addEventListener("cancel", event => {
  event.preventDefault();
  closeRescan();
});
rescanDialog?.addEventListener("close", () => {
  if (rescanDialog.open) return;
  stopRescanCamera();
  rescanMessage("");
  closeRemoteContextualInfo();
  const opener = rescanOpener;
  rescanOpener = null;
  if (opener?.isConnected && opener.getClientRects().length && !opener.disabled && !opener.closest("[inert]")) {
    opener.focus({preventScroll:true});
  }
  remoteModalClosed("rescan");
});
// The scan sheet joins the shared modal key dispatcher: it owns Tab and
// Escape only while it is the most recently opened layer still open.
registerRemoteModal("rescan", {rank: 9, native: true, isOpen: () => Boolean(rescanDialog?.open),
  root: () => rescanDialog, initialFocus: () => document.getElementById("remote-rescan-close"),
  escape: () => closeRescan()});
// The camera never runs in the background; a sheet still open on return resumes it.
// A photo decode cancelled by hiding restores the idle message, not "reading".
function syncRescanVisibility() {
  if (!rescanDialog?.open || !rescanScanner) return;
  if (document.hidden) {
    stopRescanCamera();
    rescanMessage(rescanIdleKey, rescanIdleError);
  } else if (rescanLive() && !rescanCameraFailed) startRescanCamera();
}
window.addEventListener("pagehide", () => { if (rescanDialog) closeRescan(); });
elements.remoteMenuToggle?.addEventListener("click", () => {
  setRemoteMenuOpen(!state.remoteMenuOpen);
});

elements.remoteQrToggle?.addEventListener("click", () => {
  setRemoteQrSectionOpen(!state.remoteQrSectionOpen);
});

elements.remoteSettingsToggle?.addEventListener("click", () => {
  setRemoteSettingsSectionOpen(!state.remoteSettingsSectionOpen);
});

let remoteContextualInfoPositionFrame = null;
let remoteContextualInfoNextId = 0;

function remoteContextualTooltipForWrap(wrap) {
  const button = wrap?.querySelector?.(".remote-info-button");
  let tooltipId = button?.getAttribute("aria-describedby");
  if (button && !tooltipId) {
    const tooltip = wrap.querySelector(".remote-tooltip-bubble");
    if (tooltip) {
      if (!tooltip.id) tooltip.id = `remote-contextual-info-${++remoteContextualInfoNextId}`;
      tooltipId = tooltip.id;
      button.setAttribute("aria-describedby", tooltipId);
    }
  }
  return tooltipId ? document.getElementById(tooltipId) : null;
}

function mountRemoteContextualTooltip(wrap) {
  const tooltip = remoteContextualTooltipForWrap(wrap);
  if (!tooltip) return null;
  tooltip.__bilikaraCloseSequence = (tooltip.__bilikaraCloseSequence || 0) + 1;
  // Keep the hidden entry frame laid out even without the Popover API.
  // Otherwise display:none skips the shared opacity/slide transition.
  tooltip.classList.add("is-closing");
  const playbackPanel = wrap?.closest?.(".playback-sheet-panel");
  if (playbackPanel && tooltip.parentElement !== playbackPanel) {
    playbackPanel.append(tooltip);
    tooltip.classList.add("is-portaled");
  }
  if (typeof tooltip.showPopover === "function") {
    tooltip.setAttribute("popover", "manual");
    if (!tooltip.matches(":popover-open")) tooltip.showPopover();
  }
  // Establish the hidden frame before toggling visibility, as on Host.
  getComputedStyle(tooltip).opacity;
  tooltip.classList.remove("is-closing");
  tooltip.classList.add("is-visible");
  return tooltip;
}

function hideRemoteContextualInfo(wrap) {
  const tooltip = remoteContextualTooltipForWrap(wrap);
  if (!tooltip) return;
  tooltip.classList.add("is-closing");
  wrap?.classList.remove("is-visible", "is-pinned");
  wrap?.querySelector?.(".remote-info-button")?.setAttribute("aria-expanded", "false");
  tooltip.classList.remove("is-visible");
  const closing = tooltip.__bilikaraCloseSequence = (tooltip.__bilikaraCloseSequence || 0) + 1;
  const animations = tooltip.getAnimations?.() || [];
  Promise.allSettled(animations.map(animation => animation.finished)).then(() => {
    if (tooltip.__bilikaraCloseSequence !== closing || wrap?.classList.contains("is-visible")) return;
    if (typeof tooltip.hidePopover === "function" && tooltip.matches(":popover-open")) tooltip.hidePopover();
    tooltip.classList.remove("is-closing");
    if (tooltip.classList.contains("is-portaled") && wrap?.isConnected) {
      tooltip.classList.remove("is-portaled");
      wrap.append(tooltip);
    }
    for (const property of ["width", "max-width", "left", "right", "top", "bottom",
      "--remote-tooltip-arrow-left", "--remote-tooltip-transform-origin"]) {
      tooltip.style.removeProperty(property);
    }
    delete tooltip.dataset.tooltipDirection;
  });
}

// A help bubble belongs to the icon. Its touch target is larger and reaches to
// one side, so the bubble keeps the distance it has around a mouse target.
function helpAnchorRect(button) {
  const icon = button.querySelector?.(".contextual-info-glyph")?.getBoundingClientRect();
  if (!icon?.width) return button.getBoundingClientRect();
  return new DOMRect(icon.left - 7, icon.top - 7, icon.width + 14, icon.height + 14);
}

function positionRemoteContextualTooltip(wrap) {
  const button = wrap?.querySelector?.(".remote-info-button");
  const tooltip = remoteContextualTooltipForWrap(wrap);
  if (!button || !tooltip || !wrap.classList.contains("is-visible")) {
    return false;
  }
  const viewportInset = 8;
  const tooltipGap = 7;
  const containerRect = tooltip.hasAttribute("popover") ? null : wrap.closest(
    ".playback-sheet-panel, .binding-sheet-panel, .remote-menu-panel, .history-export-dialog",
  )?.getBoundingClientRect();
  const boundaryLeft = Math.max(viewportInset, (containerRect?.left ?? viewportInset) + (containerRect ? 8 : 0));
  const boundaryRight = Math.min(
    window.innerWidth - viewportInset,
    (containerRect?.right ?? (window.innerWidth - viewportInset)) - (containerRect ? 8 : 0),
  );
  const boundaryTop = Math.max(viewportInset, (containerRect?.top ?? viewportInset) + (containerRect ? 8 : 0));
  const boundaryBottom = Math.min(
    window.innerHeight - viewportInset,
    (containerRect?.bottom ?? (window.innerHeight - viewportInset)) - (containerRect ? 8 : 0),
  );
  const buttonRect = helpAnchorRect(button);
  const widthLimit = Math.min(320, Math.max(0, boundaryRight - boundaryLeft));
  tooltip.style.width = "max-content";
  tooltip.style.maxWidth = `${Math.round(widthLimit)}px`;
  tooltip.style.left = "0px";
  tooltip.style.right = "auto";
  tooltip.style.top = "0px";
  tooltip.style.bottom = "auto";
  const tooltipRect = tooltip.getBoundingClientRect();
  const width = tooltipRect.width;
  const height = tooltipRect.height;
  const buttonCenter = buttonRect.left + (buttonRect.width / 2);
  const left = Math.max(
    boundaryLeft,
    Math.min(buttonCenter - (width / 2), boundaryRight - width),
  );
  const spaceAbove = buttonRect.top - boundaryTop - tooltipGap;
  const spaceBelow = boundaryBottom - buttonRect.bottom - tooltipGap;
  let direction = "up";
  if (spaceAbove < height && spaceBelow >= height) {
    direction = "down";
  } else if (spaceAbove < height && spaceBelow < height && spaceBelow > spaceAbove) {
    direction = "down";
  }
  const preferredTop = direction === "up"
    ? buttonRect.top - tooltipGap - height
    : buttonRect.bottom + tooltipGap;
  const top = Math.max(boundaryTop, Math.min(preferredTop, boundaryBottom - height));
  const arrowCenter = Math.max(10, Math.min(width - 10, buttonCenter - left));
  const offsetParent = tooltip.offsetParent;
  const offsetParentRect = offsetParent?.getBoundingClientRect();
  const offsetLeft = (offsetParentRect?.left ?? 0) + (offsetParent?.clientLeft ?? 0);
  const offsetTop = (offsetParentRect?.top ?? 0) + (offsetParent?.clientTop ?? 0);
  tooltip.dataset.tooltipDirection = direction;
  tooltip.style.left = `${Math.round(left - offsetLeft)}px`;
  tooltip.style.top = `${Math.round(top - offsetTop)}px`;
  tooltip.style.setProperty("--remote-tooltip-arrow-left", `${arrowCenter - 6}px`);
  tooltip.style.setProperty(
    "--remote-tooltip-transform-origin",
    `${Math.round(arrowCenter)}px ${direction === "up" ? "bottom" : "top"}`,
  );
  return true;
}

function syncVisibleRemoteContextualTooltipPosition() {
  remoteContextualInfoPositionFrame = null;
  document.querySelectorAll(".info-trigger-wrap.is-visible").forEach(positionRemoteContextualTooltip);
}

function scheduleRemoteContextualTooltipPositionSync() {
  if (remoteContextualInfoPositionFrame !== null) {
    return;
  }
  remoteContextualInfoPositionFrame = window.requestAnimationFrame(
    syncVisibleRemoteContextualTooltipPosition,
  );
}

function setRemoteContextualInfoVisible(wrap, { pinned = false } = {}) {
  if (!wrap) {
    return false;
  }
  document.querySelectorAll(".info-trigger-wrap.is-visible").forEach((candidate) => {
    if (candidate === wrap) {
      return;
    }
    hideRemoteContextualInfo(candidate);
  });
  mountRemoteContextualTooltip(wrap);
  wrap.classList.add("is-visible");
  wrap.classList.toggle("is-pinned", pinned);
  wrap.querySelector(".remote-info-button")?.setAttribute("aria-expanded", "true");
  positionRemoteContextualTooltip(wrap);
  return true;
}

function closeRemoteContextualInfo({ includePinned = true } = {}) {
  let closed = false;
  document.querySelectorAll(".info-trigger-wrap.is-visible").forEach((wrap) => {
    if (!includePinned && wrap.classList.contains("is-pinned")) {
      return;
    }
    closed = true;
    hideRemoteContextualInfo(wrap);
  });
  return closed;
}

function showRemoteContextualInfoTransient(wrap, source) {
  if (wrap?.classList.contains("is-pinned")) {
    return true;
  }
  const pinned = document.querySelector(".info-trigger-wrap.is-pinned");
  if (source === "pointer" && pinned && pinned !== wrap) {
    return false;
  }
  return setRemoteContextualInfoVisible(wrap);
}

// Remote help opens by tap/click or keyboard focus, never by hover.
function bindRemoteContextualInfo(region) {
  const wrap = region.querySelector(".info-trigger-wrap");
  region.addEventListener("focusin", (event) => {
    if (!event.target.closest(".remote-info-button")) {
      return;
    }
    showRemoteContextualInfoTransient(wrap, "keyboard");
  });
  region.addEventListener("focusout", () => {
    window.setTimeout(() => {
      if (
        !wrap?.classList.contains("is-pinned")
        && !region.contains(document.activeElement)
      ) {
        hideRemoteContextualInfo(wrap);
      }
    }, 0);
  });
}
document.querySelectorAll(".remote-contextual-info-region").forEach(bindRemoteContextualInfo);

elements.playbackSheetSummaryCopy?.addEventListener("click", (event) => {
  const wrapper = event.target.closest("[data-playback-metadata-field].is-disclosable");
  if (!wrapper) {
    return;
  }
  openPlaybackMetadataPopover(wrapper);
});

elements.playbackSheetSummaryCopy?.addEventListener("keydown", (event) => {
  const wrapper = event.target.closest("[data-playback-metadata-field].is-disclosable");
  if (!wrapper || (event.key !== "Enter" && event.key !== " ")) {
    return;
  }
  event.preventDefault();
  openPlaybackMetadataPopover(wrapper);
});

document.addEventListener("click", (event) => {
  if (
    state.playbackMetadataPopoverField
    && !event.target.closest("#playback-metadata-popover")
    && !event.target.closest("[data-playback-metadata-field].is-disclosable")
  ) {
    closePlaybackMetadataPopover();
  }

  if (state.audioVariantBarExpanded
    && !event.target.closest("#audio-variant-bar")
    && !event.target.closest("#audio-variant-popover")) {
    setAudioVariantPopoverOpen(false);
  }

  const infoBtn = event.target.closest(".remote-info-button");
  if (infoBtn) {
    const wrap = infoBtn.closest(".info-trigger-wrap");
    event.preventDefault();
    event.stopPropagation();
    if (wrap?.classList.contains("is-pinned")) {
      closeRemoteContextualInfo();
    } else {
      closeRemoteContextualInfo();
      setRemoteContextualInfoVisible(wrap, { pinned: true });
    }
  } else if (!event.target.closest(".remote-tooltip-bubble")) {
    closeRemoteContextualInfo();
  }

  if (state.remoteMenuOpen && !event.target.closest("#remote-header-menu")) {
    setRemoteMenuOpen(false);
  }
});

document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") {
    if (closePlaybackMetadataPopover({ restoreFocus: true })) {
      event.preventDefault();
      event.stopImmediatePropagation();
      return;
    }
    if (closeRemoteContextualInfo()) {
      event.preventDefault();
      event.stopImmediatePropagation();
      return;
    }
    if (state.remoteMenuOpen) {
      setRemoteMenuOpen(false, { restoreFocus: true });
      event.preventDefault();
      event.stopImmediatePropagation();
    }
  }
});

window.addEventListener("resize", scheduleRemoteContextualTooltipPositionSync);
window.addEventListener("resize", positionAudioVariantPopover);
window.addEventListener("resize", handlePlaybackSheetViewportChange);
window.addEventListener("resize", schedulePlaybackDockMarquee);
window.visualViewport?.addEventListener("resize", handlePlaybackSheetViewportChange);
window.addEventListener("blur", () => closeRemoteContextualInfo());
window.addEventListener("scroll", event => {
  if (!event.target.closest?.(".remote-tooltip-bubble")) closeRemoteContextualInfo();
}, true);
for (const scroller of [elements.playbackSheetBody, elements.playbackSheetPrimary, elements.playbackSheetSecondary]) {
  scroller?.addEventListener("scroll", () => {
    if (state.audioVariantBarExpanded && scroller.contains(elements.audioVariantBar)) {
      setAudioVariantPopoverOpen(false);
    }
    if (state.playbackMetadataPopoverField) {
      positionPlaybackMetadataPopover();
    }
  }, { passive: true });
}
elements.playbackSheetBody?.addEventListener("change", (event) => {
  if (event.target.matches?.('input[type="range"], input[type="number"]')) {
    schedulePlaybackSheetAdaptiveLayout({ force: true, interactionEnded: true });
  }
});
elements.playbackSheetBody?.addEventListener("focusout", (event) => {
  if (event.target.matches?.('input[type="range"], input[type="number"]')) {
    schedulePlaybackSheetAdaptiveLayout({ force: true, interactionEnded: true });
  }
});

elements.refreshButton.addEventListener("click", async () => {
  const button = elements.refreshButton;
  if (button.disabled) return;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  try {
    await fetchState({ force: true });
    setFormMessage(t("remote.refreshed"));
  } catch (error) {
    setFormMessage(error.message, true);
  } finally {
    button.disabled = false;
    button.removeAttribute("aria-busy");
  }
});

elements.remoteAvSyncPanel?.addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-av-step], button[data-reset-av-offset], button[data-av-delay-lock]");
  if (!button) {
    return;
  }
  if (button.disabled) {
    return;
  }
  if (button.hasAttribute("data-reset-av-offset")) {
    await dispatchRemoteAvDelayAction({ type: "reset_local" });
    return;
  }
  if (button.hasAttribute("data-av-delay-lock")) {
    await dispatchRemoteAvDelayAction({ type: "toggle_lock" });
    return;
  }
  await dispatchRemoteAvDelayAction({ type: "adjust", delta_ms: Number(button.dataset.avStep || "0") });
});

elements.remoteAvOffsetInput?.addEventListener("change", async (event) => {
  await setRemoteAvOffset(event.target.value);
});

elements.remoteAvOffsetInput?.addEventListener("keydown", async (event) => {
  if (event.key !== "Enter") {
    return;
  }
  event.preventDefault();
  await setRemoteAvOffset(event.target.value);
});

globalThis.BilikaraVolumeControl?.bind({
  slider: elements.remoteVolumeSlider,
  value: elements.remoteVolumeValue,
  mute: elements.remoteVolumeMuteButton,
  t,
  getValue: () => currentRemoteVolumePercent(),
  getAutomatic: () => state.data?.automatic_volume,
  bindInfo: (region) => bindRemoteContextualInfo(region),
  closeInfo: () => closeRemoteContextualInfo(),
  modal: { register: registerRemoteModal, opened: remoteModalOpened, closed: remoteModalClosed },
  // Slider, editor and inline -/+ alike: a nonzero volume unmutes and 0 keeps
  // the mute state, matching the Host. Rapid input merges into one write.
  onInput: (percent) => setRemoteVolumeSettings({
    volumePercent: percent,
    isMuted: percent > 0 ? false : currentRemoteMuted(),
  }, { debounce: true }),
  onCommit: (percent) => setRemoteVolumeSettings({
    volumePercent: percent,
    isMuted: percent > 0 ? false : currentRemoteMuted(),
  }),
  onStep: (percent) => setRemoteVolumeSettings({
    volumePercent: percent,
    isMuted: percent > 0 ? false : currentRemoteMuted(),
  }, { debounce: true }),
});

elements.remoteVolumeMuteButton?.addEventListener("click", async () => {
  await setRemoteVolumeSettings({
    isMuted: !currentRemoteMuted(state.data?.player_settings),
  });
});

elements.remoteKeyShiftPanel?.addEventListener("click", async (event) => {
  const button = event.target.closest("button");
  if (!button) {
    return;
  }
  const currentKey = currentRemoteKeyShift(state.data?.player_settings);
  if (button.id === "remote-key-shift-reset-button") {
    await setRemoteKeyShift(0);
  } else if (button.id === "remote-key-shift-dec-button") {
    await setRemoteKeyShift(currentKey - 1);
  } else if (button.id === "remote-key-shift-inc-button") {
    await setRemoteKeyShift(currentKey + 1);
  }
});

elements.remoteKeyShiftInput?.addEventListener("change", async (event) => {
  await setRemoteKeyShift(event.target.value);
});

elements.remoteKeyShiftInput?.addEventListener("keydown", async (event) => {
  if (event.key !== "Enter") {
    return;
  }
  event.preventDefault();
  await setRemoteKeyShift(event.target.value);
});

async function toggleRemoteIdentityAway() {
  if (!state.remoteIdentity.registered || state.remoteIdentitySaving) {
    return;
  }
  const entries = Array.isArray(state.data?.session_user_entries) ? state.data.session_user_entries : [];
  const ownEntry = entries.find((entry) => entry.id === state.remoteIdentity.userId)
    || entries.find((entry) => entry.name === state.remoteIdentity.name);
  const nextAway = !Boolean(ownEntry?.away);
  state.remoteIdentitySaving = true;
  renderRemoteIdentity();
  try {
    const payload = await apiPostExactStateCommand("/api/session-users/away", { away: nextAway });
    if (payload?.state) {
      applySnapshot(payload.state);
    }
  } catch (error) {
    setAppMessage?.(error?.message || "暂离状态更新失败", true);
  } finally {
    state.remoteIdentitySaving = false;
    renderRemoteIdentity();
  }
}

elements.remoteIdentityAway?.addEventListener("click", toggleRemoteIdentityAway);
elements.remoteIdentityRename?.addEventListener("click", openRemoteIdentityRename);
elements.remoteIdentityCancel?.addEventListener("click", closeRemoteIdentityRename);
elements.remoteIdentityClose?.addEventListener("click", closeRemoteIdentityRename);
elements.remoteIdentityBackdrop?.addEventListener("click", closeRemoteIdentityRename);
elements.remoteIdentityForm?.addEventListener("submit", submitRemoteIdentity);

elements.gatchaButton.addEventListener("click", handleGatchaDraw);
elements.gatchaRetryButton.addEventListener("click", handleGatchaDraw);

elements.gatchaPoolConfigToggle?.addEventListener("click", async () => {
  await openPoolConfigSheet();
});

document.addEventListener("click", async (event) => {
  const root = state.ratingPromptElement;
  if (!root || !root.contains(event.target)) {
    return;
  }
  const tabButton = event.target.closest("[data-rating-tab]");
  if (tabButton) {
    setRatingPromptActiveTab(tabButton.dataset.ratingTab || "current");
    return;
  }
  const scoreButton = event.target.closest("[data-rating-score]");
  if (scoreButton) {
    if (scoreButton.disabled || !isItemRateable(activeRatingPromptItem())) return;
    state.ratingPromptScoreDirty = true;
    state.ratingPromptScore = Math.max(1, Math.min(5, Number(scoreButton.dataset.ratingScore || "5")));
    renderRatingStars();
    return;
  }
  const addUpButton = event.target.closest("[data-rating-add-up]");
  if (addUpButton) {
    const promptItem = activeRatingPromptItem();
    const uid = ratingOwnerUid(promptItem);
    if (addUpButton.disabled) return;
    if (!uid) {
      setAppMessage(t("rating.missingUidMessage"), true);
      return;
    }
    addUpButton.disabled = true;
    addUpButton.setAttribute("aria-busy", "true");
    addUpButton.textContent = t("rating.addingUp");
    try {
      // The Host may only have queued it so far.
      const result = await addGatchaUid(uid);
      setAppMessage(result?.queued ? gatchaUidResultMessage(result, uid) : t("rating.addedUp"));
    } catch (error) {
      setAppMessage(error.message || t("rating.addFailed"), true);
    } finally {
      addUpButton.removeAttribute("aria-busy");
      if (state.ratingPromptElement === root) renderRatingPromptContent();
    }
    return;
  }
  const submitButton = event.target.closest("[data-rating-submit]");
  if (submitButton) {
    if (submitButton.disabled || !isItemRateable(activeRatingPromptItem())) return;
    closeRatingPrompt({ submit: true, trigger: submitButton });
    return;
  }
  if (event.target.closest("[data-rating-close]")) {
    closeRatingPrompt({ submit: false, trigger: event.target.closest("[data-rating-close]") });
  }
});

elements.refreshGatchaCacheButton?.addEventListener("click", async () => {
  if (state.gatchaRefreshSaving) return;
  if (gatchaTaskBusy()) {
    setGatchaUidMessage(gatchaTaskBusyMessage(), true);
    renderSourceManagementControls();
    return;
  }
  state.gatchaRefreshSaving = true;
  renderSourceManagementControls();
  setGatchaUidLoadingMessage(t("gatcha.refreshingBackground"));
  try {
    const result = await refreshGatchaCache();
    await fetchState({ force: false });
    setGatchaUidMessage(result?.started === false ? t("gatcha.busyFallback") : t("gatcha.refreshStarted"));
  } catch (error) {
    setGatchaUidMessage(error.message, true);
  } finally {
    state.gatchaRefreshSaving = false;
    renderSourceManagementControls();
  }
});

elements.sourcesFavlistPullForm?.addEventListener("submit", async (event) => {
  event.preventDefault();
  await previewGatchaFavlistFromInput(elements.sourcesFavlistUidInput, { messageTarget: "sources-favorites" });
});

elements.gatchaConfirmButton.addEventListener("click", async () => {
  await confirmGatchaCandidate();
});

elements.bindingSheetClose?.addEventListener("click", () => {
  closeBindingSheet();
});

elements.bindingSheetCancel?.addEventListener("click", () => {
  closeBindingSheet();
});

elements.bindingSheetBackdrop?.addEventListener("click", () => {
  closeBindingSheet();
});

elements.bindingSheetConfirm?.addEventListener("click", async () => {
  await confirmBindingSheet();
});

elements.gatchaFavlistSheetClose?.addEventListener("click", () => {
  closeGatchaFavlistSheet();
});

elements.gatchaFavlistSheetCancel?.addEventListener("click", () => {
  closeGatchaFavlistSheet();
});

elements.gatchaFavlistSheetBackdrop?.addEventListener("click", () => {
  closeGatchaFavlistSheet();
});

elements.gatchaFavlistSheetConfirm?.addEventListener("click", async () => {
  await confirmGatchaFavlistSheet();
});

elements.poolConfigSheetClose?.addEventListener("click", () => {
  closePoolConfigSheet();
});

elements.poolConfigSheetCancel?.addEventListener("click", () => {
  closePoolConfigSheet();
});

elements.poolConfigSheetBackdrop?.addEventListener("click", () => {
  closePoolConfigSheet();
});

elements.poolConfigScope?.addEventListener("change", ({ currentTarget }) => {
  if (state.poolConfigData) state.poolConfigData.scope = currentTarget.value;
  window.BilikaraCatalogCategories.updatePoolVisibility(currentTarget, currentTarget.value);
});
elements.poolConfigWeightSlider?.addEventListener("input", () => {
  updatePoolConfigWeightLabel();
});
// Column heads count the selected sources as the user ticks them.
[elements.poolConfigUidOptions, elements.poolConfigFavlistOptions].forEach((list) => {
  list?.addEventListener("change", (event) => {
    if (event.target?.matches?.('input[type="checkbox"]')) {
      window.BilikaraCatalogCategories?.syncPoolBalance(elements.poolConfigSheet, t);
    }
  });
});

elements.poolConfigSheetReset?.addEventListener("click", () => {
  resetPoolConfigControls();
});

elements.poolConfigUidSelectAll?.addEventListener("click", () => {
  setPoolConfigChecked("gatcha-pool-uid", true);
});

elements.poolConfigUidSelectNone?.addEventListener("click", () => {
  setPoolConfigChecked("gatcha-pool-uid", false);
});

elements.poolConfigFavlistSelectAll?.addEventListener("click", () => {
  setPoolConfigChecked("gatcha-pool-favlist", true);
});

elements.poolConfigFavlistSelectNone?.addEventListener("click", () => {
  setPoolConfigChecked("gatcha-pool-favlist", false);
});

elements.poolConfigSheetSave?.addEventListener("click", async () => {
  await submitPoolConfigSheet();
});

elements.reorderConfirmSheetClose?.addEventListener("click", () => {
  closeReorderConfirmSheet();
});

elements.reorderConfirmSheetCancel?.addEventListener("click", () => {
  closeReorderConfirmSheet();
});

elements.reorderConfirmSheetBackdrop?.addEventListener("click", () => {
  closeReorderConfirmSheet();
});

elements.reorderConfirmSheetConfirm?.addEventListener("click", async () => {
  await confirmReorderConfirmSheet();
});

elements.bindingSheet?.addEventListener("change", renderBindingAccordion);

elements.bindingVideoToggle?.addEventListener("click", () => {
  state.bindingAccordion.video = !state.bindingAccordion.video;
  renderBindingAccordion();
});

elements.bindingAudioToggle?.addEventListener("click", () => {
  state.bindingAccordion.audio = !state.bindingAccordion.audio;
  renderBindingAccordion();
});

function remoteRestartContext() {
  const item = state.data?.current_item, generation = state.data?.playback_generation;
  const status = currentPlayerStatus(item);
  return { key: `${item?.id}:${item?.item_incarnation_id}:${generation}`,
    itemId: item?.id, generation, title: item?.display_title || item?.title,
    enabled: canRemoteControlPlayer(item, frontendPlaybackMode(state.data?.playback_mode))
      && ["playing", "paused", "ready-paused", "ended"].includes(status?.observed_phase) };
}
let restartControlSync = null;
playbackRestartMenu = globalThis.BilikaraPlaybackRestart?.create({
  firstUse: globalThis.BilikaraPlaybackRestart.firstUseStore?.("remote") || null,
  // Any dialog above the sheet (the volume editor too) would hide the hint, and
  // the unseen hint would take a tap meant for that dialog.
  canShowHint: () => playbackSheetIsOpen() && topRemoteModal()?.id === "playback"
    && !anotherRemoteModalIsOpen() && !playbackSheetGesture?.active,
  handleEscape: false, // The playback layer of the modal key dispatcher closes it.
  anchor: elements.playerControlPanel.querySelector('[data-control-action="next-track"]'),
  iconSource: elements.playerControlPanel.querySelector('[data-control-action="seek-relative"][data-delta="-15"]'),
  getContext: remoteRestartContext, label: t,
  onBusy: busy => {
    state.playerControlPendingAction = busy ? "restart" : "";
    if (busy) restartControlSync = beginPlayerControlStatusSync(state.data?.current_item);
    renderPlayerControls(state.data?.current_item, frontendPlaybackMode(state.data?.playback_mode));
  },
  onRestart: async context => {
    await globalThis.BilikaraPlaybackRestart.restart({ context,
      isCurrent: () => remoteRestartContext().key === context.key,
      post: apiPostExactStateCommand });
    setFormMessage(t("player.restartSent"));
  },
  onError: () => { clearPlayerControlStatusSync(restartControlSync); setFormMessage(t("player.restartFailed"), true); },
});

elements.audioVariantBar.addEventListener("click", (event) => {
  const toggleButton = event.target.closest('button[data-action="toggle-audio-variants"]');
  if (toggleButton) {
    setAudioVariantPopoverOpen(!state.audioVariantBarExpanded);
  }
});

async function handleAudioVariantSelection(event) {
  const button = event.target.closest("button[data-variant-id]");
  const currentItem = state.data?.current_item;
  if (!button || button.disabled || !currentItem) {
    return;
  }
  if (button.dataset.itemId !== currentItem.id) {
    return;
  }
  if (button.dataset.bound !== "true") {
    await window.BilikaraPartSelector.cacheAudio({
      item: currentItem, page: Number(button.dataset.page), snapshot: state.data,
      post: apiPostExactStateCommand,
      refresh: () => renderAudioVariantBar(state.data?.current_item, frontendPlaybackMode(state.data?.playback_mode)),
      reportError: message => setFormMessage(message, true),
    });
    return;
  }

  setAudioVariantPopoverOpen(false);
  if (audioVariantSwitchLocked()) {
    return;
  }

  const nextVariantId = button.dataset.variantId || "";
  const selectedVariant = selectedAudioVariantForItem(currentItem);
  if (!nextVariantId || nextVariantId === selectedVariant?.id) {
    return;
  }

  const remux = state.data?.media_output?.audio_track_switch === "remux";
  try {
    state.audioVariantSwitchInFlight = true;
    state.audioVariantSwitchUnlockAt = Date.now() + audioVariantSwitchDebounceMs;
    renderAudioVariantBar(currentItem, frontendPlaybackMode(state.data?.playback_mode));
    const outcome = await apiPostExactStateCommand("/api/player/audio-variant", {
      item_id: currentItem.id,
      variant_id: nextVariantId,
      expected_item_incarnation_id: currentItem.item_incarnation_id,
    }, { timeoutMs: audioVariantRequestTimeoutMs });
    if (outcome.commandApplied) {
      const activeItem = state.data?.current_item;
      const activeVariant = activeItem ? selectedAudioVariantForItem(activeItem) : null;
      if (!remux || activeVariant?.id === nextVariantId) {
        setFormMessage(t("player.switchedPart", { part: activeVariant?.label || nextVariantId }));
      }
    } else {
      state.audioVariantSwitchUnlockAt = 0;
    }
  } catch (error) {
    setFormMessage(window.BilikaraPartSelector.selectionError(error), true);
  } finally {
    state.audioVariantSwitchInFlight = false;
    scheduleAudioVariantSwitchUnlock();
  }
}
elements.audioVariantBar.addEventListener("click", handleAudioVariantSelection);
elements.audioVariantPopover?.addEventListener("click", handleAudioVariantSelection);

elements.playerControlPanel.addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-control-action]");
  if (!button) {
    return;
  }
  const action = button.dataset.controlAction || "";
  if (action === "next-track") {
    await sendPlayerNext();
    return;
  }
  const deltaSeconds = Number(button.dataset.delta || "0");
  await sendPlayerControl(action, deltaSeconds);
});

let playbackSeekRevealOnly = false;
const playbackSeek = globalThis.BilikaraPlaybackRestart?.seekGesture(elements.playbackSheetSeek, () => remoteRestartContext().key);
const playbackSeekIsStale = () => Boolean(playbackSeek?.stale());
elements.playerControlPanel.addEventListener("input", (event) => {
  const seek = event.target.closest('input[data-control-action="seek-absolute"]');
  if (!seek || seek.disabled) {
    return;
  }
  if (playbackSeekRevealOnly || playbackSeekIsStale()) {
    state.playbackSheetSeekScrubbing = false;
    paintPlaybackClockSurfaces();
    return;
  }
  state.playbackSheetSeekScrubbing = true;
  paintPlaybackSheetSeekPreview(Number(seek.value || 0));
});

elements.playbackSheetSeek?.addEventListener("pointerdown", event => {
  if (elements.playbackSheetSeek.disabled || !event.isPrimary || event.button !== 0) return;
  playbackSeekRevealOnly = !elements.playbackSheetSeek.classList.contains("is-engaged");
  if (playbackSeekRevealOnly) {
    // Reveal only. Prevent the range's native track-jump and retain the real
    // current value; a subsequent pointer gesture or keyboard action can seek.
    event.preventDefault();
    elements.playbackSheetSeek.classList.add("is-engaged");
    elements.playbackSheetSeek.focus({ preventScroll: true });
  }
});
// Chromium's touch range default can run even when pointerdown was canceled.
// Keep the entire first gesture reveal-only, including delayed input/change.
elements.playbackSheetSeek?.addEventListener("touchstart", event => {
  if (playbackSeekRevealOnly) event.preventDefault();
}, { passive: false });
elements.playbackSheetSeek?.addEventListener("keydown", event => {
  if (["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"].includes(event.key)) {
    playbackSeekRevealOnly = false;
    elements.playbackSheetSeek.classList.add("is-engaged");
  }
});
elements.playbackSheet?.addEventListener("pointerdown", event => {
  if (event.target !== elements.playbackSheetSeek) {
    playbackSeekRevealOnly = false;
    elements.playbackSheetSeek?.classList.remove("is-engaged");
  }
});
for (const name of ["pointercancel", "blur"]) {
  elements.playbackSheetSeek?.addEventListener(name, () => {
    if (name === "pointercancel" || !state.playerControlPendingAction) {
      elements.playbackSheetSeek.classList.remove("is-engaged");
    }
    if (!state.playbackSheetSeekScrubbing) return;
    state.playbackSheetSeekScrubbing = false;
    paintPlaybackClockSurfaces();
    schedulePlaybackSheetAdaptiveLayout({ force: true, interactionEnded: true });
  });
}

elements.playerControlPanel.addEventListener("change", async (event) => {
  const seek = event.target.closest('input[data-control-action="seek-absolute"]');
  if (!seek || seek.disabled || state.playerControlPendingAction) {
    return;
  }
  const stale = playbackSeekIsStale();
  playbackSeek?.settle();
  if (playbackSeekRevealOnly || stale) {
    state.playbackSheetSeekScrubbing = false;
    paintPlaybackClockSurfaces();
    return;
  }
  const targetSeconds = Number(seek.value || 0);
  state.playbackSheetSeekScrubbing = false;
  try {
    await sendPlayerControl("seek-absolute", targetSeconds);
  } finally {
    paintCurrentPlaybackClock();
    schedulePlaybackSheetAdaptiveLayout({ force: true, interactionEnded: true });
    // Disabling while the command is pending drops native range focus. Restore
    // it only if the user is still working here, not after another interaction.
    if (state.playbackSheetOpen && seek.classList.contains("is-engaged") && !seek.disabled) {
      seek.focus({ preventScroll: true });
    }
  }
});

elements.queueViewButton.addEventListener("click", () => {
  state.listView = "queue";
  render();
});

elements.historyViewButton.addEventListener("click", () => {
  state.listView = "history";
  render();
});

elements.currentCacheState?.addEventListener("click", async (event) => {
  const retryBtn = event.target.closest("#current-cache-retry");
  if (!retryBtn) {
    return;
  }
  event.stopPropagation();
  const itemId = retryBtn.dataset.id;
  const itemIncarnationId = retryBtn.dataset.itemIncarnationId;
  if (!itemId || !itemIncarnationId) {
    return;
  }
  if (retryBtn.getAttribute("aria-busy") === "true") {
    return;
  }
  const song = state.data?.current_item, local = Boolean(localVideo?.isLocal(song));
  if (!await confirmRemoteAction({
    title: local ? "localVideo.cache.retry" : "service.retryCache",
    message: t(local ? "localVideo.cache.retryConfirm" : "cache.retryConfirm", { title: song?.display_title || t("request.thisSong") }),
    action: local ? "localVideo.cache.retry" : "service.retryCache",
  })) {
    return;
  }
  const originallyDisabled = retryBtn.disabled;
  retryBtn.disabled = true;
  retryBtn.setAttribute("aria-busy", "true");
  try {
    const outcome = await apiPostExactStateCommand("/api/cache/retry", {
      item_id: itemId,
      expected_item_incarnation_id: itemIncarnationId,
      force: true,
    });
    render();
    if (outcome.commandApplied) {
      setFormMessage(t(local ? "localVideo.cache.retryStarted" : "cache.retryStarted"));
    }
  } catch (error) {
    setFormMessage(local ? localVideo.retryError(song, error.message, t) : error.message, true);
  } finally {
    retryBtn.disabled = originallyDisabled;
    retryBtn.removeAttribute("aria-busy");
  }
});

window.BilikaraPlayStats?.install({ t, request: (url, signal) => fetch(url, { headers: clientHeaders(), signal }),
  access: () => state.data?.capabilities?.stats_v2,
  bindInfo: region => bindRemoteContextualInfo(region),
  closeInfo: () => closeRemoteContextualInfo(),
  modal: { register: registerRemoteModal, opened: remoteModalOpened, closed: remoteModalClosed } });

window.BilikaraExportGuard.keepBusyPlace(document);
window.BilikaraExportGuard.bindBackdropDismiss(elements.duplicateDialog, () => true);
window.BilikaraCastRecovery?.install({
  t, remote: true,
  getData: () => state.data,
  request: (url, payload) => apiPost(url, payload),
  accept: snapshot => { if (applyStateSnapshot(snapshot)) render(); },
  onError: message => setFormMessage(message, true),
  // A public room cannot reach the Host's LAN casting actions.
  actionsAvailable: () => window.BilikaraRemoteTransport?.mode === "local",
  open: dialog => {
    closeRemoteContextualInfo();
    dialog.showModal();
    remoteModalOpened("castRecovery");
    positionVisibleDialog(dialog);
  },
  close: dialog => dialog.close(),
});
// Buttons, programmatic close, cancel, native close and pagehide all end in
// the close event; a rapid reopen keeps the layer (it is still open).
elements.castRecoveryDialog?.addEventListener("close", () => remoteModalClosed("castRecovery"));
window.addEventListener("resize", positionVisibleDialogs);
window.visualViewport?.addEventListener("resize", positionVisibleDialogs);
window.visualViewport?.addEventListener("scroll", positionVisibleDialogs);
window.addEventListener("pagehide", () => {
  if (elements.duplicateDialog.open) elements.duplicateDialog.close("cancel");
  window.BilikaraCastRecovery?.close();
});
elements.historyExportButton?.addEventListener("click", openHistoryExportDialog);
elements.historyExportClose?.addEventListener("click", closeHistoryExportDialog);
elements.historyExportSource?.addEventListener("change", syncHistoryExportPreview);
elements.historyExportDialog?.addEventListener("close", () => {
  if (elements.historyExportDialog.open) return;
  window.BilikaraRemoteModeExport?.cancel();
  unlockPlaybackSheetDocumentScroll();
  if (historyExportRestoreFocus) elements.historyExportButton?.focus({ preventScroll: true });
  remoteModalClosed("historyExport");
});
elements.historyExportDialog?.addEventListener("click", (event) => {
  if (event.target !== elements.historyExportDialog) return;
  const rect = elements.historyExportDialog.getBoundingClientRect();
  if (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom) {
    closeHistoryExportDialog();
  }
});

elements.historyExportImageButton?.addEventListener("click", async () => {
  await exportHistory("image");
  // The range may have changed while the export held both buttons.
  syncHistoryExportPreview();
});

elements.historyExportCsvButton?.addEventListener("click", async () => {
  await exportHistory("csv");
  syncHistoryExportPreview();
});

elements.historyList.addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-action]");
  if (!button) {
    return;
  }

  if (button.dataset.action === "toggle-menu") {
    const wrap = button.closest(".history-actions-wrap");
    const content = wrap?.querySelector(".menu-content");
    if (content) {
      const isHidden = content.classList.contains("hidden");
      closeOpenMenus();
      if (isHidden) {
        content.classList.remove("hidden");
        content.classList.remove("no-animate");
        window.BilikaraMediaList?.trackActions(content, true);
        state.openHistoryMenuId = button.dataset.url;
        button.setAttribute("aria-expanded", "true");
        if (event.detail === 0) content.querySelector("button:not(:disabled)")?.focus({ preventScroll: true });
      }
    }
    return;
  }

  const url = button.dataset.url;
  if (!url) {
    return;
  }
  closeOpenMenus();
  const position = button.dataset.action === "history-next" ? "next" : "tail";
  if (button.localVideo) {
    await window.BilikaraExportGuard.createExportGuard([button]).run(() =>
      window.BilikaraLocalVideos?.current?.request(button.localVideo, position, true));
  } else await handleAddByHistory(url, position);
});

document.addEventListener("click", (event) => {
  if (!event.target.closest(".queue-actions-wrap") && !event.target.closest(".history-actions-wrap")) {
    closeOpenMenus();
  }
});

// Modal layers (identity, confirmations, export, rating, binding and playback
// sheets, scan, KTV) are dispatched in opening order by the modal key
// dispatcher above. Only non-modal popups remain here.
document.addEventListener("keydown", (event) => {
  if (event.key !== "Escape") {
    return;
  }
  if (state.audioVariantBarExpanded) {
    setAudioVariantPopoverOpen(false, { restoreFocus: true });
  } else if (state.openQueueMenuId || state.openHistoryMenuId) {
    closeOpenMenus({ restoreFocus: true });
  } else {
    return;
  }
  event.preventDefault();
  event.stopImmediatePropagation();
});

window.addEventListener("bilikara:requester-appearance", () => {
  schedulePlaybackDockMarquee();
  if (playbackSheetIsOpen()) schedulePlaybackSheetAdaptiveLayout({ force: true });
});

async function recoverLanForeground() {
  if (window.BilikaraRemoteTransport?.mode === "internet" || document.hidden || !state.lanStreamStarted ||
      state.foregroundProbe || state.finishManualReconnect) return;
  const now = Date.now();
  const healthy = () => state.eventStreamHealthy && state.eventSource?.readyState === 1;
  if ((healthy() && now - state.eventStreamLastFrameAt < 3000) || now - state.lastLanForeground < 1000) return;
  state.lastLanForeground = now;
  state.foregroundProbe = true;
  state.lanSnapshotReads?.forEach(controller => controller.abort());
  clearStateFallbackTimer();
  clearEventStreamReconnectTimer();
  try {
    await fetchState({ force: false });
    const maxAge = state.data?.capabilities?.event_heartbeat ? nativeEventStreamDeadlineMs : 15_000;
    if (healthy() && Date.now() - state.eventStreamLastFrameAt < maxAge) return;
  } catch { /* The old stream can look open even after a failed probe. */ }
  finally { state.foregroundProbe = false; }
  if (state.disconnectSent || state.remoteSessionReentering || state.finishManualReconnect) return;
  startLanRecoveryWindow();
  window.BilikaraKtvRemote?.away();
  state.eventStreamRetryMs = eventStreamInitialRetryMs;
  connectStateStream();
}

document.addEventListener("visibilitychange", () => {
  if (window.BilikaraRemoteTransport?.mode !== "internet") {
    state.lanDisplaySuspended = document.hidden;
    if (document.hidden) {
      window.clearTimeout(state.foregroundWindow);
      state.foregroundWindow = null;
    } else renderRemoteConnectionStatus();
  }
  if (document.hidden) {
    clearViewportScaleResetTimers();
    blurActiveEditableElement();
    return;
  }
  void recoverLanForeground();
  scheduleViewportScaleReset();
});
document.addEventListener("visibilitychange", syncRescanVisibility);

window.addEventListener("pageshow", event => {
  if (event?.persisted) {
    // Keeping a page in BFCache does not prove the transport survived. Preserve
    // live connections, otherwise let the existing transport authenticate again.
    // KTV restoration reads current permission only; it never resumes receiver I/O.
    state.disconnectSent = false;
    // Advance the KTV visibility sequence before the stream reconnects with it.
    void window.BilikaraKtvRemote?.restorePage();
    void fetchRemoteIdentity();
    if (window.BilikaraRemoteTransport?.mode === "internet" && !state.eventSource) connectStateStream();
  }
  void recoverLanForeground();
  window.requestAnimationFrame(() => {
    blurActiveEditableElement();
  });
  scheduleViewportScaleReset();
});

window.addEventListener("focus", () => {
  void recoverLanForeground();
  scheduleViewportScaleReset();
});
window.addEventListener("online", recoverLanForeground);
window.addEventListener("remote-foreground", recoverLanForeground);
document.addEventListener("resume", recoverLanForeground);

if (window.visualViewport) {
  window.visualViewport.addEventListener("resize", () => {
    if (document.hidden || isEditableElement(document.activeElement) || currentViewportScale() <= 1.01) {
      return;
    }
    scheduleViewportScaleReset();
  });
}

window.addEventListener("pagehide", blurActiveEditableElement);
window.addEventListener("pagehide", clearViewportScaleResetTimers);
window.addEventListener("pagehide", event => {
  window.BilikaraKtvRemote?.suspendPage(event?.persisted !== false);
  window.BilikaraPlayStats?.dispose();
  if(event?.persisted){
    flushClientPendingRatings();
    clearStateFallbackTimer();
    clearEventStreamReconnectTimer();
  }else disconnectClient();
});

function playbackSheetIsOpen() {
  return Boolean(
    state.playbackSheetOpen
    && elements.playbackSheet
    && !elements.playbackSheet.classList.contains("hidden"),
  );
}

function remoteIdentityModalIsOpen() {
  return Boolean(
    elements.remoteIdentityModal
    && !elements.remoteIdentityModal.classList.contains("hidden"),
  );
}

function syncRemoteShellInert() {
  if (!elements.remoteShell) {
    return;
  }
  const playbackSheetOwnsPage = Boolean(
    elements.playbackSheet
    && !elements.playbackSheet.classList.contains("hidden"),
  );
  if (elements.playbackSheet && state.playbackSheetOpen) {
    elements.playbackSheet.inert = Boolean(state.ratingPromptElement || remoteIdentityModalIsOpen());
  }
  elements.remoteShell.inert = Boolean(
    playbackSheetOwnsPage
    || state.ratingPromptElement
    || remoteIdentityModalIsOpen(),
  );
}

function anotherRemoteModalIsOpen() {
  return Boolean(
    elements.duplicateDialog?.open
    || elements.castRecoveryDialog?.open
    || elements.historyExportDialog?.open
    || elements.ktvRemoteDialog?.open
    || state.ratingPromptElement
    || remoteIdentityModalIsOpen()
    || state.bindingSheetOpen
    || state.gatchaFavlistSheetOpen
    || state.poolConfigSheetOpen
    || state.reorderConfirmSheetOpen,
  );
}

function prefersReducedMotion() {
  return Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches);
}

function lockPlaybackSheetDocumentScroll() {
  if (state.playbackSheetScrollLock) {
    return;
  }
  // Keep the playback lifecycle marker until its closing animation finishes.
  // The shared modal observer contains scroll input without repositioning the page.
  state.playbackSheetScrollLock = true;
  document.body.classList.add("playback-sheet-scroll-locked");
}

function unlockPlaybackSheetDocumentScroll() {
  if (state.playbackSheetOpen || state.ratingPromptElement || elements.historyExportDialog?.open) {
    return;
  }
  if (!state.playbackSheetScrollLock) return;
  state.playbackSheetScrollLock = null;
  document.body.classList.remove("playback-sheet-scroll-locked");
}

function trapFocusWithin(root, event, preferredElement = null) {
  if (event.key !== "Tab" || !root) {
    return false;
  }
  const focusable = [...root.querySelectorAll(
    'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])',
  )].filter((element) => (
    !element.hidden
    && !element.classList.contains("hidden")
    && !element.closest?.("[hidden], .hidden, [inert]")
    && element.getAttribute("aria-hidden") !== "true"
    && element.getClientRects?.().length !== 0
  ));
  if (!focusable.length) {
    event.preventDefault();
    preferredElement?.focus?.({ preventScroll: true });
    return true;
  }
  const first = focusable[0];
  const last = focusable[focusable.length - 1];
  const active = document.activeElement;
  if (event.shiftKey && (active === first || !root.contains(active))) {
    event.preventDefault();
    last.focus({ preventScroll: true });
    return true;
  }
  if (!event.shiftKey && (active === last || !root.contains(active))) {
    event.preventDefault();
    first.focus({ preventScroll: true });
    return true;
  }
  return false;
}

// One key dispatcher for every Remote modal layer. Each layer registers how
// to tell it is open, its root, its first control and its Escape action, and
// reports when it opens and closes. Tab and Escape go only to the layer that
// opened last among those still open, never by focus position or class name.
// Native dialogs opened with showModal() render in the top layer and make the
// rest of the page inert, so every open native layer sits above every div
// layer, even one that opened later (for example a late binding sheet behind
// the scan dialog). Within each group the latest opening wins. A layer whose
// opening was not reported (none today) sits below reported ones, ordered by
// rank. The store lives on the function so layers that open while this script
// is still loading are recorded before registration.
// Layers with an exit animation stay open until it has finished and report
// their closing only then. Those that define closing() (volume, playStats,
// historyExport, identity, rating, songDetail and the four bottom sheets until
// .hidden) absorb Tab and Escape while they are the top and leaving, so a
// quick second press cannot reach the layer below. The playback sheet has no
// closing(): it stays open through its gesture exit and another Escape only
// settles the same close. duplicate, rescan and ktv close at once, and the
// join gate has no exit. Every Remote <dialog> and aria-modal surface is
// registered here (tests/remote_modal_inventory.test.mjs keeps the list).
function remoteModalStore() {
  return remoteModalStore.value || (remoteModalStore.value = {layers: new Map(), openedAt: new Map(), sequence: 0});
}
function registerRemoteModal(id, spec) {
  const store = remoteModalStore();
  const layer = {id, rank: 0, native: false, lastFocus: null, ...spec};
  store.layers.set(id, layer);
  return () => {
    if (store.layers.get(id) !== layer) return;
    store.layers.delete(id);
    store.openedAt.delete(id);
  };
}
function openRemoteModalLayers() {
  const store = remoteModalStore();
  const order = layer => store.openedAt.get(layer.id) ?? -1;
  return [...store.layers.values()]
    .filter(layer => layer.isOpen())
    .sort((a, b) => (Number(a.native) - Number(b.native)) || (order(a) - order(b)) || (a.rank - b.rank));
}
// A div layer inside an ancestor made inert by another layer (for example a
// binding sheet in #remote-shell under the rename dialog) cannot take focus,
// so it does not take the keys either; it keeps its opening record and
// becomes the top again when the covering layer closes. A layer's own inert
// root while it is leaving does not count, and native dialogs keep priority.
function remoteModalCovered(layer) {
  if (layer.native) return false;
  return Boolean(layer.root?.()?.parentElement?.closest("[inert]"));
}
function topRemoteModal() {
  const layers = openRemoteModalLayers().filter(layer => !remoteModalCovered(layer));
  return layers[layers.length - 1] || null;
}
function remoteModalOpened(id) {
  const store = remoteModalStore();
  store.openedAt.set(id, ++store.sequence);
}
function remoteModalClosed(id) {
  const store = remoteModalStore(), layer = store.layers.get(id);
  if (layer?.isOpen()) return;
  store.openedAt.delete(id);
  if (layer) layer.lastFocus = null;
  // Return focus to the layer that is now on top, where it last was.
  const next = topRemoteModal();
  const root = next?.root?.();
  if (!root || root.contains(document.activeElement)) return;
  const usable = element => element?.isConnected && root.contains(element) && !element.disabled
    && element.getClientRects().length && !element.closest("[hidden], .hidden, [inert]");
  const target = usable(next.lastFocus) ? next.lastFocus : next.initialFocus?.();
  target?.focus?.({ preventScroll: true });
}
document.addEventListener("focusin", event => {
  for (const layer of openRemoteModalLayers()) {
    if (layer.root?.()?.contains(event.target)) layer.lastFocus = event.target;
  }
});
document.addEventListener("keydown", event => {
  if (event.key !== "Tab" && event.key !== "Escape") return;
  const top = topRemoteModal();
  if (!top) return;
  if (top.closing?.()) {
    event.preventDefault();
    event.stopImmediatePropagation();
    return;
  }
  if (event.key === "Tab") {
    const root = top.root?.();
    if (!root) return; // A layer without its own focus loop keeps native Tab.
    event.stopImmediatePropagation();
    trapFocusWithin(root, event, top.initialFocus?.());
    return;
  }
  event.preventDefault();
  event.stopImmediatePropagation();
  // Transient annotations inside the top layer close before the layer itself.
  if (closePlaybackMetadataPopover({ restoreFocus: true }) || closeRemoteContextualInfo()) return;
  top.escape();
}, true);
// The bottom sheets drop their open flag when they start to slide out and add
// .hidden when the slide ends; they count as open (and closing) until then.
const sheetVisible = sheet => Boolean(sheet && !sheet.classList.contains("hidden"));
registerRemoteModal("binding", {rank: 1, isOpen: () => sheetVisible(elements.bindingSheet),
  closing: () => !state.bindingSheetOpen,
  root: () => elements.bindingSheet, initialFocus: () => elements.bindingSheetClose, escape: () => closeBindingSheet()});
registerRemoteModal("gatchaFavlist", {rank: 2, isOpen: () => sheetVisible(elements.gatchaFavlistSheet),
  closing: () => !state.gatchaFavlistSheetOpen,
  root: () => elements.gatchaFavlistSheet, initialFocus: () => elements.gatchaFavlistSheetClose,
  escape: () => closeGatchaFavlistSheet()});
registerRemoteModal("poolConfig", {rank: 3, isOpen: () => sheetVisible(elements.poolConfigSheet),
  closing: () => !state.poolConfigSheetOpen,
  root: () => elements.poolConfigSheet, initialFocus: () => elements.poolConfigSheetClose,
  escape: () => closePoolConfigSheet()});
registerRemoteModal("reorderConfirm", {rank: 4, isOpen: () => sheetVisible(elements.reorderConfirmSheet),
  closing: () => !state.reorderConfirmSheetOpen,
  root: () => elements.reorderConfirmSheet, initialFocus: () => elements.reorderConfirmSheetClose,
  escape: () => closeReorderConfirmSheet()});
// The replay menu and the audio variant popover live inside the playback sheet
// and close before the sheet itself. The replay menu leaves Escape to this layer.
registerRemoteModal("playback", {rank: 5, isOpen: () => playbackSheetIsOpen(),
  root: () => elements.playbackSheetPanel, initialFocus: () => elements.playbackSheetCollapse,
  escape: () => {
    if (playbackRestartMenu?.isOpen()) playbackRestartMenu.close({ focus: true });
    else if (state.audioVariantBarExpanded) setAudioVariantPopoverOpen(false, { restoreFocus: true });
    else closePlaybackSheet();
  }});
// A closing rating card stays in the document until its exit animation ends.
registerRemoteModal("rating", {rank: 6,
  isOpen: () => Boolean(state.ratingPromptElement || state.ratingPromptClosingElement),
  closing: () => !state.ratingPromptElement,
  root: () => state.ratingPromptElement || state.ratingPromptClosingElement,
  initialFocus: () => state.ratingPromptElement?.querySelector(".rating-close"),
  escape: () => closeRatingPrompt({ submit: false })});
registerRemoteModal("historyExport", {rank: 7, native: true, isOpen: () => Boolean(elements.historyExportDialog?.open),
  closing: () => Boolean(elements.historyExportDialog?.classList.contains("closing")),
  root: () => elements.historyExportDialog, initialFocus: () => elements.historyExportClose,
  escape: () => closeHistoryExportDialog()});
// The cast recovery explanation (cast-recovery.js) is a native dialog that
// can open above any layer when a control is refused during a recovery.
// Escape closes it unless one of its actions is pending, the same fence as
// its native cancel and backdrop.
registerRemoteModal("castRecovery", {rank: 12, native: true, isOpen: () => Boolean(elements.castRecoveryDialog?.open),
  root: () => elements.castRecoveryDialog, initialFocus: () => document.getElementById("cast-recovery-close"),
  escape: () => {
    if (!elements.castRecoveryDialog.querySelector("[aria-busy='true']")) window.BilikaraCastRecovery?.close();
  }});
registerRemoteModal("duplicate", {rank: 10, native: true, isOpen: () => Boolean(elements.duplicateDialog?.open),
  root: () => elements.duplicateDialog, initialFocus: () => elements.duplicateDialog?.querySelector("[autofocus]"),
  escape: () => elements.duplicateDialog.close("cancel")});
// Registration cannot be dismissed; Escape there only ends a rename.
registerRemoteModal("identity", {rank: 11, isOpen: () => remoteIdentityModalIsOpen(),
  closing: () => elements.remoteIdentityModal.classList.contains("closing"),
  root: () => elements.remoteIdentityModal, initialFocus: () => elements.remoteIdentityInput,
  escape: () => closeRemoteIdentityRename()});
// The public room join gate (remote-transport-client.js) cannot be dismissed:
// Tab stays inside it and Escape does nothing. The client reports its
// showing and hiding; the overlay element is created on first use.
const internetJoinOverlay = () => document.querySelector(".internet-remote-join-overlay");
registerRemoteModal("internetJoin", {rank: 14,
  isOpen: () => Boolean(internetJoinOverlay() && !internetJoinOverlay().classList.contains("hidden")),
  root: () => internetJoinOverlay(), initialFocus: () => document.querySelector(".internet-remote-join-overlay[data-dead-end] .ghost-button")
    || document.getElementById("internet-join-identity"),
  escape: () => {}});
// The volume editor (volume-control.js), the phone play statistics sheet
// (play-stats.js) and the song detail (song-detail.js) register themselves
// through the modal hooks passed to them above.

function openPlaybackSheet({ animate = true } = {}) {
  if (!state.data || !elements.playbackSheet || anotherRemoteModalIsOpen()) {
    return false;
  }
  if (animate && playbackSheetGesture?.animateTo) return playbackSheetGesture.animateTo(true);
  if (playbackSheetGesture?.active) playbackSheetGesture.cancel({ restore: false });
  setRemoteMenuOpen(false);
  closeRemoteContextualInfo();
  state.playbackSheetTransitionSequence += 1;
  if (state.playbackSheetCloseTimer) {
    window.clearTimeout(state.playbackSheetCloseTimer);
    state.playbackSheetCloseTimer = null;
  }
  state.playbackSheetOpen = true;
  remoteModalOpened("playback");
  elements.playbackSheet.classList.remove("hidden", "is-closing");
  elements.playbackSheet.removeAttribute("inert");
  elements.playbackSheet.setAttribute("aria-hidden", "false");
  elements.playbackDock?.setAttribute("aria-expanded", "true");
  lockPlaybackSheetDocumentScroll();
  syncRemoteShellInert();
  renderAudioVariantBar(
    state.data.current_item,
    frontendPlaybackMode(state.data.playback_mode),
  );
  state.playbackMetadataLayoutSignature = "";
  void elements.playbackSheetPanel?.offsetHeight;
  elements.playbackSheet.classList.add("is-open");
  schedulePlaybackSheetAdaptiveLayout({ force: true });
  playbackRestartMenu?.refresh();
  if (document.documentElement.dataset.remoteInputModality === "keyboard") {
    elements.playbackSheetCollapse?.focus?.({ preventScroll: true });
  }
  return true;
}

function closePlaybackSheet({ immediate = false, restoreFocus = true, animate = true } = {}) {
  if (!immediate && animate && state.playbackSheetOpen && playbackSheetGesture?.animateTo) {
    playbackRestartMenu?.close({ immediate: true });
    setAudioVariantPopoverOpen(false);
    closePlaybackMetadataPopover();
    if (playbackSheetGesture.animateTo(false, { restoreFocus })) return;
  }
  playbackSheetGesture?.cancel({ restore: false });
  playbackRestartMenu?.close({ immediate: true });
  elements.playbackSheetSeek?.classList.remove("is-engaged");
  if (!elements.playbackSheet) {
    return;
  }
  const wasVisible = !elements.playbackSheet.classList.contains("hidden");
  if (!wasVisible && !state.playbackSheetOpen) {
    return;
  }

  setAudioVariantPopoverOpen(false);
  closePlaybackMetadataPopover();
  state.playbackSheetOpen = false;
  remoteModalClosed("playback");
  state.playbackMetadataLayoutSignature = "";
  state.playbackMetadataLayoutPendingSignature = "";
  state.playbackMetadataLayoutViewportChange = false;
  state.playbackMetadataLayoutInteractionEnded = false;
  state.playbackMetadataLayoutDeferred = false;
  if (state.playbackMetadataLayoutFrame !== null) {
    window.cancelAnimationFrame(state.playbackMetadataLayoutFrame);
    state.playbackMetadataLayoutFrame = null;
  }
  state.playbackSheetTransitionSequence += 1;
  const sequence = state.playbackSheetTransitionSequence;
  if (state.playbackSheetCloseTimer) {
    window.clearTimeout(state.playbackSheetCloseTimer);
    state.playbackSheetCloseTimer = null;
  }
  elements.playbackSheet.classList.remove("is-open");
  elements.playbackSheet.classList.add("is-closing");
  elements.playbackSheet.setAttribute("aria-hidden", "true");
  elements.playbackSheet.setAttribute("inert", "");
  elements.playbackDock?.setAttribute("aria-expanded", "false");

  const finishClose = () => {
    if (sequence !== state.playbackSheetTransitionSequence || state.playbackSheetOpen) {
      return;
    }
    state.playbackSheetCloseTimer = null;
    elements.playbackSheet.classList.add("hidden");
    elements.playbackSheet.classList.remove("is-closing");
    unlockPlaybackSheetDocumentScroll();
    syncRemoteShellInert();
    if (
      restoreFocus
      && document.documentElement.dataset.remoteInputModality === "keyboard"
      && elements.playbackDock
      && !elements.playbackDock.classList.contains("hidden")
    ) {
      elements.playbackDock.focus({ preventScroll: true });
    }
  };

  if (immediate || prefersReducedMotion()) {
    finishClose();
    return;
  }
  state.playbackSheetCloseTimer = window.setTimeout(finishClose, 220);
}

function retirePlaybackSheetForModal() {
  if (playbackSheetIsOpen()) {
    closePlaybackSheet({ immediate: true, restoreFocus: false });
    return true;
  }
  return false;
}

function retireTransientPlaybackModalForModal() {
  if (elements.historyExportDialog?.open) closeHistoryExportDialog({ restoreFocus: false });
  const retiredPlaybackSheet = retirePlaybackSheetForModal();
  if (state.ratingPromptElement) {
    closeRatingPrompt({ submit: false, restoreFocus: false });
  }
  return retiredPlaybackSheet;
}

function initPlaybackSheet() {
  playbackSheetGesture = globalThis.BilikaraPlaybackSheetGestures?.create({
    dock: elements.playbackDock, sheet: elements.playbackSheet, panel: elements.playbackSheetPanel,
    header: elements.playbackSheetPanel?.querySelector(".playback-sheet-status-header"),
    body: elements.playbackSheetBody,
    scrollers: [elements.playbackSheetBody, elements.playbackSheetPrimary, elements.playbackSheetSecondary],
    collapse: elements.playbackSheetCollapse,
    isOpen: () => state.playbackSheetOpen,
    canUse: () => Boolean(state.data && !anotherRemoteModalIsOpen()),
    getKey: () => remoteRestartContext().key,
    open: () => openPlaybackSheet({ animate: false }),
    close: options => closePlaybackSheet({ ...options, animate: false }),
    layout: () => applyPlaybackSheetAdaptiveLayout(),
    onFinish: () => {
      schedulePlaybackSheetAdaptiveLayout({ force: true, interactionEnded: true });
      playbackRestartMenu?.refresh();
    },
  });
  elements.playbackDock?.addEventListener("click", openPlaybackSheet);
  document.fonts?.ready?.then(() => {
    schedulePlaybackSheetAdaptiveLayout({ force: true });
    schedulePlaybackDockMarquee();
  });
  elements.playbackSheetCollapse?.addEventListener("click", () => {
    closePlaybackSheet();
  });
  elements.playbackSheetBackdrop?.addEventListener("click", () => {
    closePlaybackSheet();
  });
}

async function startRemoteSession() {
  hydrateLocalPreferences();
  initPlaybackSheet();
  const [, catalogReady] = await Promise.all([loadTranslations(), window.BilikaraCatalogCategories?.load(fetch).then(() => true, () => false)]);
  if (catalogReady === false) setAppMessage(t("gatcha.catalogUnavailable"), true);
  renderRemoteConnectionStatus();
  initSearchDetailController();
  window.BilikaraLocalVideos?.install({
    remote:true, t, language:() => state.language, headers:clientHeaders, get:fetch, post:apiPost,
    identity:() => state.remoteIdentity.userId, positionDialog:positionVisibleDialog,
    registered:snapshot => Boolean(selectedRequesterName() && state.remoteIdentity.userId && state.remoteIdentity.sessionId)
      && state.remoteIdentity.sessionId === snapshot.remote_session_id && !state.clientId.startsWith("weak-"),
    requester:() => selectedRequesterName() || setFormMessage(t("session.requireRequester"), true),
    active:() => state.remoteRequestView === "search" && state.remoteSearchMode === "local",
    add:submitAddRequest, turn:requestTurn, duplicate:duplicateConfirmMessage,
    requested(data, position) {
      applyStateSnapshot(data, {forceRender:true});
      setRequestedMessage(t(position === "next" ? "request.addedNext" : "request.addedTail"));
    },
    notify:setAppMessage, detail:searchDetailController, formatBytes, formatDuration:formatSearchDuration,
    bindInfo:bindRemoteContextualInfo, closeInfo:closeRemoteContextualInfo,
    modal: { register: registerRemoteModal, opened: remoteModalOpened, closed: remoteModalClosed },
  });
  syncRemoteRequestViewSelection();
  renderRemoteIdentity();
  renderGatchaView();
  await fetchRemoteIdentity();
  try {
    await fetchState();
  } catch (error) {
    setFormMessage(error.message, true);
  }
  state.lanStreamStarted = true;
  connectStateStream();
}

// One document lock for every visible Remote modal, including nested editors.
// Keep it until the last closing animation finishes; the top menu is not modal.
(function installRemoteModalScrollLock() {
  const selector = '.song-detail-view, .rating-modal, .binding-sheet, .remote-identity-modal, .playback-sheet, dialog';
  let locked = false;
  let touch = null;
  const visible = element => (element.tagName !== 'DIALOG' || element.open)
    && !element.closest('[hidden], .hidden') && element.getClientRects().length;
  function sync() {
    const open = [...document.querySelectorAll(selector)].some(visible);
    const help = document.querySelector(".info-trigger-wrap.is-visible");
    if (help && (!help.getClientRects().length || help.closest("[inert], .hidden, [hidden]")
        || (document.querySelector("dialog[open]") && !help.closest("dialog[open]")))) closeRemoteContextualInfo();
    if (open === locked) return;
    locked = open;
    document.documentElement.classList.toggle('remote-modal-scroll-locked', locked);
  }
  // Keep the root in normal flow: fixing body changes scrollY/viewport geometry
  // even when its negative top visually disguises the jump. Consume only input
  // that would scroll the background, including chaining at a panel boundary.
  function scrollable(target, dx, dy) {
    const boundary = target?.closest?.(selector);
    if (!boundary || !visible(boundary)) return null;
    const horizontal = Math.abs(dx) > Math.abs(dy);
    const delta = horizontal ? dx : dy;
    for (let element = target; element; element = element.parentElement) {
      const style = getComputedStyle(element);
      const overflow = horizontal ? style.overflowX : style.overflowY;
      const position = horizontal ? element.scrollLeft : element.scrollTop;
      const extent = horizontal ? element.scrollWidth - element.clientWidth : element.scrollHeight - element.clientHeight;
      if (/^(auto|scroll)$/.test(overflow) && extent > 1
        && (delta < 0 ? position > 0 : position < extent - 1)) return element;
      if (element === boundary) break;
    }
    return null;
  }
  document.addEventListener('wheel', event => {
    if (locked && !event.ctrlKey && !scrollable(event.target, event.deltaX, event.deltaY)) event.preventDefault();
  }, {passive:false});
  document.addEventListener('touchstart', event => {
    touch = event.touches.length === 1 ? {x:event.touches[0].clientX, y:event.touches[0].clientY} : null;
  }, {passive:true});
  document.addEventListener('touchmove', event => {
    if (!touch || event.touches.length !== 1) return;
    const next = {x:event.touches[0].clientX, y:event.touches[0].clientY};
    const dx = touch.x - next.x, dy = touch.y - next.y;
    // Native range dragging also uses touchmove's default action. Keep that
    // horizontal gesture inside the panel while blocking background scrolling.
    const rangeDrag = Math.abs(dx) > Math.abs(dy)
      && event.target.matches?.('input[type="range"]:not(:disabled)')
      && event.target.closest(selector);
    // A scroll that already runs ends at its edge by itself.
    if (locked && event.cancelable && !rangeDrag && !scrollable(event.target, dx, dy)) event.preventDefault();
    touch = next;
  }, {passive:false});
  document.addEventListener('keydown', event => {
    if (!locked || event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey
      || !['ArrowUp','ArrowDown','ArrowLeft','ArrowRight','PageUp','PageDown','Home','End',' '].includes(event.key)
      || event.target.closest?.('input,textarea,select,[contenteditable="true"]')
      || (event.key === ' ' && event.target.closest?.('button,[role="button"]'))) return;
    const delta = ['ArrowUp','ArrowLeft','PageUp','Home'].includes(event.key) || (event.key === ' ' && event.shiftKey) ? -1 : 1;
    const horizontal = ['ArrowLeft','ArrowRight'].includes(event.key);
    const element = scrollable(event.target, horizontal ? delta : 0, horizontal ? 0 : delta);
    event.preventDefault();
    if (element) {
      const amount = ['Home','End'].includes(event.key) ? element.scrollHeight
        : event.key.startsWith('Arrow') ? 40 : element.clientHeight * 0.9;
      element.scrollBy(horizontal ? delta * amount : 0, horizontal ? 0 : delta * amount);
    }
  });
  new MutationObserver(sync).observe(document.body, {
    subtree: true, childList: true, attributes: true, attributeFilter: ['class', 'hidden', 'open'],
  });
  sync();
})();

// Before the gestures: a step back that only removes an entry must not end them.
const remoteBack = window.bilikaraRemoteBack || /\bbilikaraRemoteMode\/1\b/.test(navigator.userAgent) ? null
  : window.BilikaraRemoteBack?.install({depth: openRemoteLevels, close: () => closeTopRemoteLayer() === true});

// Remote's Request card is an isolated genuine sub-tab scope. Its standalone
// Gatcha card and Queue are not adjacent leaves of that scope.
if (window.BilikaraSubTabSwipe) {
  const modes = (buttons, key) => [...buttons].map(button => ({id:button.dataset[key],
    hidden:button.hidden||button.classList.contains('hidden')||button.getAttribute('aria-hidden')==='true',
    disabled:button.disabled||button.getAttribute('aria-disabled')==='true'}));
  const tree = () => [{id:'request',children:modes(elements.remoteRequestViewButtons,'remoteRequestView').map(node => {
    const children = {search:modes(elements.remoteSearchModeButtons,'remoteSearchMode'),
      discover:modes(elements.remoteDiscoverModeButtons,'remoteDiscoverMode'),
      sources:modes(elements.remoteSourcesModeButtons,'remoteSourcesMode')}[node.id];
    return children ? {...node,children} : node;
  })}];
  const current = () => {
    const view = state.remoteRequestView;
    const child = {search:state.remoteSearchMode,discover:state.remoteDiscoverMode,sources:state.remoteSourcesMode}[view];
    return `request.${view}${child ? `.${child}` : ''}`;
  };
  const panel = () => [...elements.remoteRequestViewPanels].find(node => !node.hidden);
  // From the tabs of a view to those of the next one, or to the common ones, where
  // the block still stands at the view that is left.
  const levels = (from, to) => {
    const deeper = Boolean(to[2]), leave = elements.remoteRequestSecondaryNav;
    return {
      leave, come: deeper ? leave : elements.remoteRequestPrimaryTabs,
      picture(draw) {
        const twin = draw(this.come);
        if (deeper) twin.querySelector('.remote-request-secondary-slot').replaceChildren(draw(remoteRequestSecondaryTablist(to[1])));
        twin.classList.remove('hidden');
        return twin;
      },
      tabs(twin) {
        if (!deeper) return [from, to].map(path => twin.querySelector(`[data-remote-request-view="${path[1]}"]`));
        const mode = `remote${to[1][0].toUpperCase()}${to[1].slice(1)}Mode`;
        for (const tab of twin.querySelectorAll('[role="tab"]')) tab.setAttribute('aria-selected', String(tab.dataset[mode] === to[2]));
        const tab = twin.querySelector('[aria-selected="true"]');
        return [tab, tab];
      },
    };
  };
  // Pages move inside the Request card, from edge to edge of it.
  const stage = (from, to) => {
    const card = document.querySelector('.request-panel'), same = from[1] === to[1];
    const id = path => same ? `remote-${path[1]}-${path[2]}-panel` : `remote-request-${path[1]}-panel`;
    const views = new Set(['quick', 'search', 'discover', 'sources'].map(view => `remote-request-${view}-panel`));
    const modes = new Set({search: ['shared', 'local'], discover: ['categories', 'name', 'artist'], sources: ['uids', 'favorites']}[to[1]]?.map(mode => `remote-${to[1]}-${mode}-panel`));
    return {from: document.getElementById(id(from)), to: document.getElementById(id(to)), stride: card.getBoundingClientRect().width,
      // The tabs of a view stand in the row above the pages, not in the page.
      shows: node => node === remoteRequestSecondaryTablist(to[1]) ? false : views.has(node.id) ? node.id === `remote-request-${to[1]}-panel` : modes.has(node.id) ? node.id === `remote-${to[1]}-${to[2]}-panel` : null,
      tabs: [from, to].map(path => document.querySelector(same ? `[data-remote-${path[1]}-mode="${path[2]}"]` : `button[data-remote-request-view="${path[1]}"]`)),
      levels: from[2] && !same && state.remoteRequestTabsExpanded ? levels(from, to) : null,
      open() { card.dataset.subtabMotion = ''; return () => { delete card.dataset.subtabMotion; }; }};
  };
  window.BilikaraSubTabSwipe.bind(document.querySelector('.request-panel'),{scope:()=>'request',tree,current,panel,stage,
    fixedZones:()=>[...document.querySelectorAll('.remote-request-tabs-viewport,.remote-request-secondary-home,[role="tablist"]')],
    commit:([,view,child])=>{
      if(view==='search') state.remoteSearchMode=child;
      if(view==='discover') state.remoteDiscoverMode=child;
      if(view==='sources') state.remoteSourcesMode=child;
      activateRemoteRequestView(view, {enter: false}); // The finger brought the page in.
    }});
}
startRemoteSession();
