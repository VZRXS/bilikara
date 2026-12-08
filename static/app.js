let playbackRestartMenu = null;
// Keep range focus cues for keyboard use without leaving them after touch input.
document.addEventListener("pointerdown", () => {
  document.documentElement.dataset.hostInputModality = "pointer";
}, true);
const pollIntervalMs = 1000;
const bannerAutoHideMs = 5000;
const backupBannerMotionMs = 360;
const stalledRetrySeconds = 5;
const localPlayerSyncIntervalMs = 120;
const localPlayerDriftToleranceSeconds = 0.045;
const localPlayerModerateSyncThresholdSeconds = 0.14;
const localPlayerHardSyncThresholdSeconds = 0.5;
const localPlayerForceSyncEpsilonSeconds = 0.015;
const localPlayerSyncSeekCooldownMs = 750;
const localPlayerSyncDiagnosticThrottleMs = 2000;
const localPlayerSeekSettlePollMs = 50;
const localPlayerSeekSettleMaxMs = 1400;
const splitPlaybackStartupWatchdogMs = 3000;
const tauriMediaSessionPositionUpdateMs = 1000;
const playerStatusMaxSeconds = 7 * 24 * 60 * 60;
const mediaPlayPromisesInFlight = new WeakMap();
const audioVariantSwitchDebounceMs = 350;
const playerClickDelayMs = 220;
const playerControlsAutoHideMs = 5000;
const defaultSongAdvanceDelaySeconds = 3;
const maxSongAdvanceDelaySeconds = 30;
const appUpdateCheckTimeoutMs = 30000;
const avDelayRequestTimeoutMs = 8000;
const fullscreenRequestToastMs = 4200;
const localAdvanceOverlayFadeMs = 500;
const localAdvanceOverlayMaxRows = 5;
const smokeTestBypassPlayerFullscreen = new URLSearchParams(window.location.search)
  .has("bilikara_smoke_bypass_fullscreen");
const developerModeRequesterName = "VZRXS";
const projectUrl = "https://github.com/VZRXS/bilikara";
const searchResultItemByElement = new WeakMap();
let searchDetailController = null;

function openExternalUrl(url) {
  if (document.documentElement?.dataset?.hostPlatform === "desktop") {
    globalThis.BilikaraDesktopPlatform?.openExternal(url).catch((error) => setAppMessage(error.message, true));
    return;
  }
  if (document.documentElement?.dataset?.nativeHost === "true" && document.documentElement?.dataset?.hostPlatform !== "desktop") {
    // External-link integration is deferred; never navigate the player away.
    setAppMessage(t("mobile.externalLinkUnavailable"));
    return;
  }
  if (window.__TAURI__) {
    apiPost("/api/app/open-url", { url }).catch((err) => {
      console.error("Failed to open URL via backend:", err);
      window.location.href = url;
    });
  } else {
    window.open(url, "_blank");
  }
}

async function openBilibiliVideo(url, trigger) {
  if (trigger?.getAttribute('aria-busy') === 'true') return false;
  if (window.BilikaraSongDetail.canonicalBilibiliUrl({url}) !== url) {
    setAppMessage(t('mobile.externalLinkUnavailable'), true);
    return false;
  }
  const disabled = trigger?.getAttribute('aria-disabled');
  trigger?.setAttribute('aria-busy', 'true');
  trigger?.setAttribute('aria-disabled', 'true');
  try {
    const platform = document.documentElement.dataset.hostPlatform;
    if (document.documentElement.dataset.nativeHost === 'true' && ['ios', 'android'].includes(platform)) {
      const adapter = platform === 'ios' ? window.BilikaraIosPlatform : window.BilikaraAndroidPlatform;
      if (typeof adapter?.openBilibiliVideo !== 'function') throw new Error('video_opener_unavailable');
      const result = await adapter.openBilibiliVideo(url);
      if (result?.opened !== true) throw new Error('video_opener_failed');
    } else if (platform === 'desktop') {
      await window.BilikaraDesktopPlatform.openExternal(url);
    } else {
      openExternalUrl(url);
    }
    return true;
  } catch {
    setAppMessage(t('mobile.externalLinkUnavailable'), true);
    return false;
  } finally {
    trigger?.removeAttribute('aria-busy');
    if (disabled == null) trigger?.removeAttribute('aria-disabled');
    else trigger?.setAttribute('aria-disabled', disabled);
  }
}

function openRemoteAccessLink(event) {
  const link = event?.currentTarget;
  const url = String(link?.href || "").trim();
  if (!url.startsWith("http://") && !url.startsWith("https://")) {
    return;
  }
  event.preventDefault();
  openExternalUrl(url);
}
const developerTagResetFieldKeys = [
  "tag_1",
  "tag_2",
  "tag_3",
  "tag_4",
  "tag_5",
  "preserved_2",
  "preserved_3",
  "preserved_4",
  "preserved_5",
];
const developerDeletePreferredFieldKeys = [
  "bvid",
  "mid",
  "title",
  "url",
  "owner_name",
  "owner_url",
  "cover_url",
  "rank",
  "played_count",
  "tag_1",
  "tag_2",
  "tag_3",
  "tag_4",
  "tag_5",
  "tag_status",
  "preserved_1",
  "preserved_2",
  "preserved_3",
  "preserved_4",
  "preserved_5",
];
const storageKeys = {
  playerVolume: "bilikara.player.volume",
  playerMuted: "bilikara.player.muted",
  language: "bilikara.ui.language",
  updateAutomatic: "bilikara.update.automatic",
  updatePreview: "bilikara.update.preview",
  theme: "bilikara.ui.theme",
};

const state = {
  clientId: createClientId(),
  disconnectSent: false,
  data: null,
  hasValidStateResponse: false,
  lastPollRenderSignature: "",
  currentTitleRenderSignature: "",
  listHeaderRenderSignature: "",
  requesterSelectRenderSignature: "",
  sessionUsersRenderSignature: "",
  remoteAccessRenderSignature: "",
  remoteAccessFailure: null,
  remoteAccessRequestSequence: 0,
  remoteAccessOutcomeSequence: 0,
  remoteAccessQrFailure: "",
  statePollInFlight: false,
  internetRemoteDisplay: null,
  cacheSettingsRenderSignature: "",
  bbdownLoginRenderSignature: "",
  gatchaUidFaceRenderSignature: "",
  gatchaUidLastToastSignature: "",
  confirmPopoverRenderSignature: "",
  historyRenderSignature: "",
  playlistEmptyRenderSignature: "",
  cacheSliderRenderSignature: "",
  advanceDelaySliderRenderSignature: "",
  advanceDelaySaving: false,
  advanceDelayDraftValue: null,
  advanceDelayQueuedValue: null,
  advanceDelaySubmittedValue: null,
  advanceDelayRequestSequence: 0,
  advanceDelayActiveRequestSequence: 0,
  cachePolicyControlRenderSignature: "",
  playerFullscreenButtonRenderSignature: "",
  volumeControlsRenderSignature: "",
  receiverVolumeDraft: null,
  queueCurrentRenderSignature: "",
  audioVariantBarRenderSignature: "",
  hostPlaybackSession: null,
  pendingHostPlaybackProgramReconciliation: null,
  hostPlaybackBootstrapRestartPending: true,
  pageHidePlaybackRestartRequired: false,
  pageHiddenPlaybackGeneration: null,
  pageRestoreRestartInFlight: false,
  audioContext: null,
  localPlayerRequestedRate: 1,
  localPlayerSyncLastSeekAt: 0,
  localPlayerSyncLastAction: "",
  localPlayerSyncLastDiagnosticAt: 0,
  localVideoHeldForAudio: false,
  localVideoDeferredRecovery: false,
  localAudioPlaybackBlocked: false,
  localVideoPlaybackBlocked: false,
  localPlaybackStartGeneration: 0,
  localPlaybackStartPromisesSettled: false,
  localPlaybackEndHandled: false,
  localPlayerControlsHideTimer: null,
  localPlayerControlsHideGeneration: 0,
  localWebKitStartRetryDone: false,
  stageControlTrayOpen: false,
  stageControlInlineCollapsed: false,
  stageMeasuredPresentationActive: false,
  stageControlTrayDirection: "up",
  stageControlTrayFocusHandler: null,
  stageResizeObserver: null,
  stageMeasureFrame: null,
  topControlPopoverPositionFrame: null,
  playbackTooltipPositionFrame: null,
  queueScrollResizeObserver: null,
  queueScrollMeasureFrame: null,
  openRowMenuTrigger: null,
  playedSessionsLoaded: false,
  playedSessionsLoadPromise: null,
  cacheSettingsOpen: false,
  remoteQrPinned: false,
  playerFullscreenRemotePinned: false,
  playerFullscreenTransitioning: false,
  playerFullscreenRevision: 0,
  playerFullscreenInteraction: null,
  presentationSettingsOpen: false,
  presentationDisplayRefreshTimer: null,
  presentationDisplayRefreshPending: false,
  presentationIdentifiersBusy: false,
  cacheLimitSaving: false,
  cacheLimitDraftValue: null,
  cacheLimitQueuedValue: null,
  cacheLimitSubmittedValue: null,
  cacheLimitRequestSequence: 0,
  cacheLimitActiveRequestSequence: 0,
  cachePolicySaving: false,
  diagnosticsBusy: false,
  recentDiagnosticErrors: [],
  stageLayoutFrozen: false,
  performanceRecording: null,
  lastPerformanceRecording: null,
  diagnosticsCopyController: null,
  applicationRestartInFlight: false,
  avOffsetSaving: false,
  volumeSaveSeq: 0,
  playerSettingsEchoSuppressUntil: 0,
  localPreferencesHydrated: false,
  audioVariantSwitchInFlight: false,
  audioVariantSwitchUnlockAt: 0,
  audioVariantSwitchTimer: null,
  audioVariantBarExpanded: false,
  audioVariantBarItemId: "",
  audioVariantPopoverDirection: "down",
  backupBannerShown: false,
  backupBannerDismissed: false,
  backupBannerMode: "",
  previousSessionPromptChecked: false,
  previousSessionPromptEligible: false,
  backupBannerTimer: null,
  backupBannerCountdownTimer: null,
  backupBannerDeadline: 0,
  backupBannerRemainingMs: bannerAutoHideMs,
  backupBannerPaused: false,
  backupDismissHover: false,
  backupBannerMotionFrame: null,
  backupBannerMotionTimer: null,
  localAdvanceInFlight: false,
  localAdvanceDelayTimer: null,
  localAdvanceCountdownTimer: null,
  localAdvanceOverlayHideTimer: null,
  localAdvanceDelayStartAt: 0,
  localAdvanceDelayDeadline: 0,
  localAdvanceOverlayDurationMs: 0,
  localAdvanceOverlayPrimaryItem: null,
  localAdvanceOverlayFollowItems: null,
  localAdvanceOverlayTotalCount: null,
  pendingSongTransitionOverlayData: null,
  pendingSongTransitionGeneration: 0,
  lastSongTransitionOverlayKey: "",
  songTransitionGeneration: 0,
  manualTransitionHoldItemId: "",
  manualTransitionHoldGeneration: 0,
  localAdvanceDelayToken: 0,
  localAdvanceDelayItemId: "",
  localShouldBePlaying: false,
  localPlayerVolume: 1,
  localPlayerMuted: false,
  pendingPlaybackRestore: null,
  lastAppliedPlayerControlSeq: 0,
  tauriMediaSessionOwner: null,
  lastTauriMediaSessionPositionAt: 0,
  dragItemId: "",
  immediateDeferTransition: null,
  dragTargetId: "",
  dragTargetAfter: false,
  confirmIntent: null,
  bindingIntent: null,
  gatchaFavlistIntent: null,
  poolConfigOpener: null,
  poolConfigRequester: "",
  startupWarningSeen: "",
  networkPortFallbackSeen: "",
  networkRefreshUnsupported: false,
  bilikaraSecretOpener: null,
  developerTagResetOpener: null,
  ratingPromptOpener: null,
  poolConfigAccepted: null,
  poolConfigDraft: null,
  poolConfigLoading: false,
  poolConfigSaving: false,
  poolConfigOpenGeneration: 0,
  poolConfigLoadSequence: 0,
  poolConfigSaveSequence: 0,
  poolConfigMessage: "",
  poolConfigMessageIsError: false,
  developerMode: false,
  bilikaraSecret: "",
  bilikaraSecretVerifying: false,
  developerTagResetItem: null,
  developerTagResetAction: "",
  developerTagResetSaving: false,
  requestWorkspaceExpansion: null,
  retryActivityById: {},
  gatchaCandidate: null,
  gatchaView: "idle",
  gatchaDrawBusy: false,
  gatchaDrawSequence: 0,
  gatchaDrawControlId: "gatcha-button",
  gatchaDrawError: "",
  gatchaMessage: "",
  gatchaMessageIsError: false,
  gatchaRequestBusy: false,
  gatchaScrollTop: 0,
  requestSubview: "quick",
  focusedRequestSubview: "quick",
  searchMode: "shared",
  focusedSearchMode: "shared",
  discoverMode: "categories",
  focusedDiscoverMode: "categories",
  sourcesMode: "uids",
  focusedSourcesMode: "uids",
  catalogAdvancedTool: "",
  requestScrollPositions: {
    search: { shared: 0, local: 0 },
    discover: { categories: 0, name: 0, artist: 0 },
    sources: { uids: 0, favorites: 0 },
  },
  requestScrollRestoring: false,
  requestScrollRestoreToken: 0,
  sourceParentScrollPositions: { followed: 0, favorites: 0 },
  sourceItemScrollPositions: { followed: 0, favorites: 0 },
  searchModeState: {
    shared: { draft: "", submitted: "", items: [], error: "", message: "", seq: 0 },
    local: { draft: "", submitted: "", items: [], error: "", message: "", seq: 0 },
  },
  requestDetailSelections: {
    shared: { selectedKey: "", origin: null, focusElement: null, closedForNavigation: false },
    local: { selectedKey: "", origin: null, focusElement: null, closedForNavigation: false },
    categories: { selectedKey: "", origin: null, focusElement: null, closedForNavigation: false },
    name: { selectedKey: "", origin: null, focusElement: null, closedForNavigation: false },
    artist: { selectedKey: "", origin: null, focusElement: null, closedForNavigation: false },
    followed: { selectedKey: "", origin: null, focusElement: null, closedForNavigation: false },
    favorites: { selectedKey: "", origin: null, focusElement: null, closedForNavigation: false },
  },
  activeRequestDetailOriginKey: "",
  sharedSearchLoading: false,
  sharedSearchSeq: 0,
  followBrowseData: null,
  followBrowseSelectedUid: "",
  followBrowseLoading: false,
  followBrowseSeq: 0,
  followBrowseQuery: "",
  followBrowseRenderSignature: "",
  favlistBrowseData: null,
  favlistBrowseSelectedFolderId: "",
  favlistBrowseLoading: false,
  favlistBrowseSeq: 0,
  favlistBrowseQuery: "",
  favlistBrowseRenderSignature: "",
  favlistBrowseReloadTimer: null,
  d1BrowseKind: "",
  d1BrowseLevel: "alphabet",
  d1BrowseLetter: "",
  d1BrowseTag: "",
  d1BrowseLocale: "",
  d1BrowseQuery: "",
  d1BrowseData: null,
  d1BrowseLoading: false,
  d1BrowseSeq: 0,
  d1BrowseError: "",
  d1BrowseModes: {
    name: {
      level: "alphabet", letter: "", tag: "", locale: "", query: "", data: null,
      tagData: null, itemData: null, loading: false, seq: 0, error: "",
      scrollPositions: { alphabet: 0, tags: 0, items: 0 },
    },
    artist: {
      level: "alphabet", letter: "", tag: "", locale: "", query: "", data: null,
      tagData: null, itemData: null, loading: false, seq: 0, error: "",
      scrollPositions: { alphabet: 0, tags: 0, items: 0 },
    },
  },
  categoryBrowseLevel: "home",
  categoryBrowseSelectedId: "",
  categoryBrowseQuery: "",
  categoryBrowseItems: [],
  categoryBrowseOffset: 0,
  categoryBrowseHasMore: false,
  categoryBrowseMatchedCount: null,
  categoryBrowseLoading: false,
  categoryBrowseSeq: 0,
  categoryBrowseError: "",
  categoryBrowseLoaded: false,
  categoryBrowseScrollPositions: { home: 0, detail: 0 },
  pendingReviewItems: [],
  pendingReviewTotal: 0,
  pendingReviewExportCount: 0,
  pendingReviewLoaded: false,
  pendingReviewAttempted: false,
  pendingReviewPages: [],
  pendingReviewPage: 0,
  pendingReviewPageTarget: null,
  pendingReviewLoading: false,
  pendingReviewApproving: false,
  pendingReviewApproval: null,
  pendingReviewSeq: 0,
  pendingReviewMessage: "",
  pendingReviewError: "",
  blacklistItems: [],
  blacklistTotal: 0,
  blacklistOffset: 0,
  blacklistLimit: 20,
  blacklistHasMore: false,
  blacklistQuery: "",
  blacklistLoaded: false,
  blacklistLoading: false,
  blacklistSeq: 0,
  blacklistMessage: "",
  blacklistError: "",
  maintenanceJobRunning: "",
  maintenanceJobMessage: "",
  maintenanceJobError: "",
  gatchaUidSaving: false,
  gatchaRefreshSaving: false,
  gatchaFavlistSaving: false,
  bbdownLoginRequesting: false,
  bbdownExpiredRetryHandled: false,
  updateAutomaticEnabled: true,
  updateAutomaticAttemptedChannels: new Set(),
  startupUpdateCheckScheduled: false,
  updatePreferenceSaveInFlight: false,
  updatePreferencesHydration: null,
  updateCheckRequestInFlight: false,
  manualUpdateCheck: null,
  reportedLastInstall: "",
  updateManualVisibleChannel: "",
  updatePreviewEnabled: false,
  ratingPromptElement: null,
  ratingPromptItem: null,
  ratingPromptItems: null,
  ratingPromptActiveTab: "current",
  ratingPromptItemId: "",
  ratingPromptBvid: "",
  ratingPromptScore: 5,
  ratingPromptScoreDirty: false,
  ratingPromptSubmissionKey: "",
  ratingPromptSubmitted: false,
  ratingPromptSeenPlayIds: new Set(),
  ratingSubmittedKeys: new Set(),
  ratingPendingKeys: new Set(),
  ratingQueuedKeys: new Set(),
  ratingSavedScores: new Map(),
  ratingOptOut: false,
  appToastTimer: null,
  presentationSession: {
    mode: "singleScreen",
    phase: "inactive",
    generation: 0,
    selectedOutputDisplayId: "",
    controllerDisplayId: "",
    hostReady: true,
    controllerReady: false,
    lastAcceptedCommandSequence: 0,
    lastAppliedCommandSequence: 0,
    playbackAuthority: "host",
    mediaRendererOwner: "host",
    recoveryReason: "",
  },
  presentationDisplayInfo: null,
  presentationDisplayError: "",
  presentationSelectedDisplayId: "",
  presentationSelectedHostDisplayId: "",
  presentationSelectionInitialized: false,
  presentationControlBusy: false,
  presentationDisplayBusy: false,
  presentationOutputRenderSignature: "",
  presentationSceneKey: "",
  presentationSceneRevision: 0,
  presentationPlaybackRevision: 0,
  presentationPlaybackPublishSignature: "",
  presentationPlaybackPublishPromise: null,
  presentationCommandApplyPromise: Promise.resolve(),
  presentationLastAppliedCommandSequence: 0,
  presentationAppliedComposition: "combined",
  presentationCompositionGeneration: 0,
  presentationHostReadyKey: "",
  presentationListenersReady: false,
  presentationUnlisteners: [],
  presentationCursorHideTimer: null,
  presentationOutputChannel: null,
  presentationOutputSenderId: `host-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`,
  presentationOutputSequence: 0,
  presentationOutputLastPublication: null,
  presentationOutputHeartbeatTimer: null,
  presentationOutputRelayPending: null,
  presentationOutputRelayInFlight: false,
  presentationHostControlBusy: false,
  presentationHostProgressScrubbing: false,
  presentationHostAnnouncementKey: "",
  presentationHostAnnouncementModel: null,
  activeHostWorkspace: "request",
  focusedHostWorkspace: "request",
  hostWorkspaceOverlayOpen: false,
  hostWorkspaceOverlayRestoreOpen: false,
  hostNarrowToolSheetActive: false,
  hostWorkspaceTransition: null,
  hostWorkspaceTransitionTimer: null,
  hostWorkspaceScrollPositions: {
    queue: 0,
    request: 0,
    random: 0,
    users: 0,
    settings: 0,
  },
  language: "zh",
  translations: {},
  translationsLoaded: false,
  theme: "light",
  mediaEngineStatus: null,
  nativeDocumentRetirement: null,
  localNativeRetirement: null,
  mediaEngineFallback: null,
  mediaEngineSwitchInFlight: false,
  hostPlaybackSessionCarry: null,
  nativeSurfaceTracker: null,
  nativeHoleFrame: null,
};

function legacyPlaybackStartStateForSession(session = state.hostPlaybackSession) {
  const phase = String(session?.phase || "");
  if (phase === "starting") {
    return "starting";
  }
  if (phase === "playing" || phase === "paused") {
    return "established";
  }
  if (phase === "needs-user-gesture") {
    return "needs-user-gesture";
  }
  if (phase === "failed") {
    return "startup-failed";
  }
  if (
    phase === "requested"
    || phase === "binding"
    || phase === "ready-paused"
    || phase === "start-retry-wait"
  ) {
    return "pending";
  }
  return "idle";
}

function setHostPlaybackSessionPhase(session, phase) {
  if (!session) {
    return false;
  }
  session.phase = phase;
  session.mediaBackend?.observe(session.mediaBackend.program, {
    type: phase === "playing" ? "playing" : phase === "failed" ? "error" : "phase",
    phase,
    ...(phase === "failed" ? { code: "legacy-playback-failed" } : {}),
  });
  return true;
}

Object.defineProperty(state, "localPlaybackStartState", {
  configurable: false,
  enumerable: true,
  get() {
    return legacyPlaybackStartStateForSession();
  },
});

const elements = {
  appShell: document.getElementById("app-shell"),
  topbar: document.querySelector(".topbar"),
  hostContentRegion: document.querySelector(".host-content-region"),
  leftColumn: document.querySelector(".left-column"),
  hostWorkspaceRegion: document.getElementById("host-workspace-region"),
  hostWorkspaceButtons: document.querySelectorAll("[data-host-workspace]"),
  hostWorkspacePanels: document.querySelectorAll("[data-host-workspace-panel]"),
  hostWorkspaceBackdrop: document.getElementById("host-workspace-backdrop"),
  developerModeTrigger: document.getElementById("developer-mode-trigger"),
  serviceStatusIndicator: document.getElementById("service-status-indicator"),
  playbackModeSummary: document.getElementById("playback-mode-summary"),
  playbackModeCurrent: document.getElementById("playback-mode-current"),
  cacheChipMeta: document.getElementById("cache-chip-meta"),
  cacheSettings: document.getElementById("cache-settings"),
  cacheSettingsToggle: document.getElementById("cache-settings-toggle"),
  cachePanel: document.getElementById("cache-panel"),
  cacheUsageDetail: document.getElementById("cache-usage-detail"),
  cachePanelVersion: document.getElementById("cache-panel-version"),
  bbdownStatusRow: document.getElementById("bbdown-status-row"),
  bbdownLoginButton: document.getElementById("bbdown-login-button"),
  bbdownLoginPanel: document.getElementById("bbdown-login-panel"),
  bbdownLoginQrImage: document.getElementById("bbdown-login-qr-image"),
  bbdownLoginQrText: document.getElementById("bbdown-login-qr-text"),
  bbdownLoginMessage: document.getElementById("bbdown-login-message"),
  bbdownLoginLink: document.getElementById("bbdown-login-link"),
  bbdownLoginRefresh: document.getElementById("bbdown-login-refresh"),
  cacheLimitSlider: document.getElementById("cache-limit-slider"),
  cacheLimitScale: document.getElementById("cache-limit-scale"),
  advanceDelaySlider: document.getElementById("advance-delay-slider"),
  advanceDelayScale: document.getElementById("advance-delay-scale"),
  cacheQualitySelect: document.getElementById("cache-quality-select"),
  cacheDownloadSourceSelect: document.getElementById("cache-download-source-select"),
  cacheHiresCheckbox: document.getElementById("cache-hires-checkbox"),
  resetOffsetCheckbox: document.getElementById("reset-offset-checkbox"),
  dataResetButton: document.getElementById("data-reset-button"),
  cacheClearButton: document.getElementById("cache-clear-button"),
  currentCacheRetryButton: document.getElementById("current-cache-retry-button"),
  playerResetButton: document.getElementById("player-reset-button"),
  updatePreviewCheckbox: document.getElementById("update-preview-checkbox"),
  updateAutomaticCheckbox: document.getElementById("update-automatic-checkbox"),
  updateCheckButton: document.getElementById("update-check-button"),
  settingsUpdateIndicator: document.getElementById("settings-update-indicator"),
  appUpdateRow: document.getElementById("app-update-row"),
  appUpdateStatus: document.getElementById("app-update-status"),
  updateCancelButton: document.getElementById("update-cancel-button"),
  updateVersionBadge: document.getElementById("update-version-badge"),
  applicationRestartRow: document.getElementById("application-restart-row"),
  applicationRestartButton: document.getElementById("application-restart-button"),
  diagnosticCopyButton: document.getElementById("diagnostic-copy-button"),
  diagnosticTextButton: document.getElementById("diagnostic-text-button"),
  diagnosticPackageButton: document.getElementById("diagnostic-package-button"),
  currentTitle: document.getElementById("current-title"),
  currentTitleText: document.getElementById("current-title-text"),
  playerPanel: document.querySelector(".player-panel"),
  playerFrame: document.getElementById("player-frame"),
  presentationHostAnnouncement: document.getElementById("presentation-host-announcement"),
  presentationHostControls: document.getElementById("presentation-host-controls"),
  presentationHostBack: document.getElementById("presentation-host-back"),
  presentationHostPlay: document.getElementById("presentation-host-play"),
  presentationHostForward: document.getElementById("presentation-host-forward"),
  presentationHostProgress: document.getElementById("presentation-host-progress"),
  presentationHostCurrentTime: document.getElementById("presentation-host-current-time"),
  presentationHostDuration: document.getElementById("presentation-host-duration"),
  presentationHostNext: document.getElementById("presentation-host-next"),
  playerFullscreenControl: document.getElementById("player-fullscreen-control"),
  playerFullscreenButton: document.getElementById("player-fullscreen-button"),
  androidFullscreenRemoteButton: document.getElementById("android-fullscreen-remote-button"),
  playerFullscreenLabel: document.getElementById("player-fullscreen-label"),
  playerFullscreenRemotePopover: document.getElementById("player-fullscreen-remote-popover"),
  playerFullscreenRemoteQrImage: document.getElementById("player-fullscreen-remote-qr-image"),
  playerFullscreenRemoteQrPlaceholder: document.getElementById("player-fullscreen-remote-qr-placeholder"),
  playerFullscreenRemoteUrl: document.getElementById("player-fullscreen-remote-url"),
  playerFullscreenRemoteUrlHint: document.getElementById("player-fullscreen-remote-url-hint"),
  playerFullscreenPublicRoom: document.getElementById("player-fullscreen-public-room"),
  playerFullscreenPublicQrImage: document.getElementById("player-fullscreen-public-qr-image"),
  playerFullscreenPublicQrPlaceholder: document.getElementById("player-fullscreen-public-qr-placeholder"),
  playerFullscreenPublicPassword: document.getElementById("player-fullscreen-public-password"),
  playerFullscreenPublicMeta: document.getElementById("player-fullscreen-public-meta"),
  playerFullscreenPublicConnectionCount: document.getElementById("player-fullscreen-public-connection-count"),
  stageControlsToggle: document.getElementById("stage-controls-toggle"),
  stageControlsClose: document.getElementById("stage-controls-close"),
  stageControlBackdrop: document.getElementById("stage-control-backdrop"),
  stageControlTray: document.getElementById("stage-control-tray"),
  stageExtendedControls: document.getElementById("stage-extended-controls"),
  fullscreenRequestToast: document.getElementById("fullscreen-request-toast"),
  presentationFeedback: document.getElementById("presentation-feedback"),
  audioVariantAnchor: document.getElementById("audio-variant-anchor"),
  audioVariantBar: document.getElementById("audio-variant-bar"),
  audioVariantToggle: document.getElementById("audio-variant-toggle"),
  audioVariantBackdrop: document.getElementById("audio-variant-backdrop"),
  audioVariantPopover: document.getElementById("audio-variant-popover"),
  avSyncPanel: document.getElementById("av-sync-panel"),
  avOffsetInput: document.getElementById("av-offset-input"),
  avOffsetResetButton: document.getElementById("av-offset-reset-button"),
  avDelayLockButton: document.getElementById("av-delay-lock-button"),
  volumePanel: document.getElementById("volume-panel"),
  volumeMuteButton: document.getElementById("volume-mute-button"),
  volumeSlider: document.getElementById("volume-slider"),
  volumeValue: document.getElementById("volume-value"),
  keyShiftPanel: document.getElementById("key-shift-panel"),
  keyShiftInput: document.getElementById("key-shift-input"),
  keyShiftDecButton: document.getElementById("key-shift-dec-button"),
  keyShiftIncButton: document.getElementById("key-shift-inc-button"),
  keyShiftResetButton: document.getElementById("key-shift-reset-button"),
  addForm: document.getElementById("add-form"),
  requesterSelect: document.getElementById("requester-select"),
  requesterEmptyButton: document.getElementById("requester-empty-button"),
  requestSessionUserNotice: document.getElementById("request-session-user-notice"),
  urlInput: document.getElementById("url-input"),
  formMessage: document.getElementById("form-message"),
  appToast: document.getElementById("app-toast"),
  sessionUserForm: document.getElementById("session-user-form"),
  sessionUserInput: document.getElementById("session-user-input"),
  sessionUsersPanel: document.getElementById("session-users-panel"),
  sessionUserList: document.getElementById("session-user-list"),
  sessionUserTrash: document.getElementById("session-user-trash"),
  backupBanner: document.getElementById("backup-banner"),
  backupTitle: document.getElementById("backup-title"),
  backupText: document.getElementById("backup-text"),
  backupActionButton: document.getElementById("backup-action-button"),
  dismissBackupButton: document.getElementById("dismiss-backup-button"),
  listTag: document.getElementById("list-tag"),
  listTitle: document.getElementById("list-title"),
  playlist: document.getElementById("playlist"),
  historyList: document.getElementById("history-list"),
  queueCount: document.getElementById("queue-count"),
  historyCount: document.getElementById("history-count"),
  queueCurrent: document.getElementById("queue-current"),
  queueCurrentProgressBadge: document.getElementById("queue-current-progress-badge"),
  queueCurrentIconWrap: document.getElementById("queue-current-icon-wrap"),
  queueCurrentTag: document.getElementById("queue-current-tag"),
  queueCurrentTitle: document.getElementById("queue-current-title"),
  queueCurrentRequester: document.getElementById("queue-current-requester"),
  queueCurrentCacheDetail: document.getElementById("queue-current-cache-detail"),
  queueCurrentRetry: document.getElementById("queue-current-retry"),
  listStage: document.getElementById("list-stage"),
  modeSwitch: document.getElementById("mode-switch"),
  presentationSettings: document.getElementById("presentation-settings"),
  presentationSettingsToggle: document.getElementById("presentation-settings-toggle"),
  presentationSettingsPanel: document.getElementById("presentation-settings-panel"),
  presentationOutputButton: document.getElementById("presentation-output-button"),
  presentationOutputStatus: document.getElementById("presentation-output-status"),
  presentationOutputSummary: document.getElementById("presentation-output-summary"),
  presentationOutputMeta: document.getElementById("presentation-output-meta"),
  presentationStateDot: document.getElementById("presentation-state-dot"),
  presentationDisplayList: document.getElementById("presentation-display-list"),
  presentationHostTargetSection: document.getElementById("presentation-host-target-section"),
  presentationHostTargetSummary: document.getElementById("presentation-host-target-summary"),
  presentationHostDisplayList: document.getElementById("presentation-host-display-list"),
  presentationIdentifyButton: document.getElementById("presentation-identify-button"),
  presentationRefreshButton: document.getElementById("presentation-refresh-button"),
  languageSwitch: document.getElementById("language-switch"),
  themeSwitch: document.getElementById("theme-switch"),
  nextButton: document.getElementById("next-button"),
  openRatingButton: document.getElementById("open-rating-button"),
  queueNextButton: document.getElementById("queue-next-button"),
  resortPlaylistButton: document.getElementById("resort-playlist-button"),
  clearPlaylistButton: document.getElementById("clear-playlist-button"),
  historyExportButton: document.getElementById("history-export-button"),
  clearHistoryButton: document.getElementById("clear-history-button"),
  playlistTemplate: document.getElementById("playlist-item-template"),
  historyTemplate: document.getElementById("history-item-template"),
  confirmPopover: document.getElementById("confirm-popover"),
  confirmExportBackdrop: document.getElementById("confirm-export-backdrop"),
  confirmText: document.getElementById("confirm-text"),
  confirmSource: document.getElementById("confirm-source"),
  confirmPageSize: document.getElementById("confirm-page-size"),
  confirmPageSizeNote: document.getElementById("confirm-page-size-note"),
  confirmCancel: document.getElementById("confirm-cancel"),
  confirmClose: document.getElementById("confirm-close"),
  confirmTitle: document.getElementById("confirm-title"),
  confirmSecondary: document.getElementById("confirm-secondary"),
  confirmOk: document.getElementById("confirm-ok"),
  bindingModal: document.getElementById("binding-modal"),
  bindingModalBackdrop: document.getElementById("binding-modal-backdrop"),
  bindingVideoOptions: document.getElementById("binding-video-options"),
  bindingAudioOptions: document.getElementById("binding-audio-options"),
  bindingModalClose: document.getElementById("binding-modal-close"),
  bindingModalCancel: document.getElementById("binding-modal-cancel"),
  bindingModalConfirm: document.getElementById("binding-modal-confirm"),
  gatchaFavlistModal: document.getElementById("gatcha-favlist-modal"),
  gatchaFavlistModalBackdrop: document.getElementById("gatcha-favlist-modal-backdrop"),
  gatchaFavlistModalText: document.getElementById("gatcha-favlist-modal-text"),
  gatchaFavlistOptions: document.getElementById("gatcha-favlist-options"),
  gatchaFavlistModalClose: document.getElementById("gatcha-favlist-modal-close"),
  gatchaFavlistModalCancel: document.getElementById("gatcha-favlist-modal-cancel"),
  gatchaFavlistModalConfirm: document.getElementById("gatcha-favlist-modal-confirm"),
  poolConfigModal: document.getElementById("gatcha-pool-config-modal"),
  poolConfigModalBackdrop: document.getElementById("gatcha-pool-config-modal-backdrop"),
  poolConfigModalClose: document.getElementById("gatcha-pool-config-modal-close"),
  poolConfigModalCancel: document.getElementById("gatcha-pool-config-modal-cancel"),
  poolConfigModalReset: document.getElementById("gatcha-pool-config-modal-reset"),
  poolConfigModalSave: document.getElementById("gatcha-pool-config-modal-save"),
  poolConfigSourceList: document.getElementById("gatcha-pool-source-list"),
  poolConfigScope: document.getElementById("gatcha-pool-scope"),
  poolConfigWeightSlider: document.getElementById("gatcha-pool-weight-slider"),
  poolConfigWeightLabel: document.getElementById("gatcha-pool-weight-label"),
  poolConfigUidOptions: document.getElementById("gatcha-pool-uid-options"),
  poolConfigFavlistOptions: document.getElementById("gatcha-pool-favlist-options"),
  poolConfigUidSelectAll: document.getElementById("gatcha-pool-uid-select-all"),
  poolConfigUidSelectNone: document.getElementById("gatcha-pool-uid-select-none"),
  poolConfigFavlistSelectAll: document.getElementById("gatcha-pool-favlist-select-all"),
  poolConfigFavlistSelectNone: document.getElementById("gatcha-pool-favlist-select-none"),
  poolConfigMessage: document.getElementById("gatcha-pool-config-message"),
  copyRemoteUrlButton: document.getElementById("copy-remote-url-button"),
  remoteQrImage: document.getElementById("remote-qr-image"),
  remoteQrPlaceholder: document.getElementById("remote-qr-placeholder"),
  remoteUrlLink: document.getElementById("remote-url-link"),
  remoteUrlHint: document.getElementById("remote-url-hint"),
  remoteMiniQrImage: document.getElementById("remote-mini-qr-image"),
  remoteMiniQrPlaceholder: document.getElementById("remote-mini-qr-placeholder"),
  remotePopoverQrImage: document.getElementById("remote-popover-qr-image"),
  remotePopoverQrPlaceholder: document.getElementById("remote-popover-qr-placeholder"),
  remotePopoverUrlLink: document.getElementById("remote-popover-url-link"),
  remotePopoverUrlHint: document.getElementById("remote-popover-url-hint"),
  remotePopoverCopyLink: document.getElementById("remote-popover-copy-link"),
  internetRemoteUrlLink: document.getElementById("internet-remote-url"),
  internetRemoteCopyLink: document.getElementById("internet-remote-copy-link"),
  windowDragRegion: document.getElementById("window-drag-region"),
  windowControls: document.getElementById("window-controls"),
  windowMinimize: document.getElementById("window-minimize"),
  windowMaximize: document.getElementById("window-maximize"),
  windowClose: document.getElementById("window-close"),
  remoteMiniControl: document.getElementById("remote-mini-control"),
  remoteMiniTrigger: document.getElementById("remote-mini-trigger"),
  remoteMiniPopover: document.getElementById("remote-mini-popover"),
  requestWorkspace: document.getElementById("host-workspace-request"),
  requestWorkspaceExpand: document.getElementById("request-workspace-expand"),
  requestWorkspaceCollapse: document.getElementById("request-workspace-collapse"),
  requestWorkspaceModal: document.getElementById("request-workspace-modal"),
  requestWorkspaceModalCard: document.getElementById("request-workspace-modal-card"),
  requestWorkspaceModalBackdrop: document.getElementById("request-workspace-modal-backdrop"),
  requestSubviewButtons: document.querySelectorAll("[data-request-view]"),
  requestSubviewPanels: document.querySelectorAll("[data-request-panel]"),
  searchModeButtons: document.querySelectorAll("[data-search-mode]"),
  searchModePanels: document.querySelectorAll("[data-search-panel]"),
  discoverModeButtons: document.querySelectorAll("[data-discover-mode]"),
  discoverModePanels: document.querySelectorAll("[data-discover-panel]"),
  discoverCategoriesPanel: document.getElementById("request-discover-categories"),
  discoverNamePanel: document.getElementById("request-discover-name"),
  discoverArtistPanel: document.getElementById("request-discover-artist"),
  catalogAdvancedMenu: document.getElementById("catalog-advanced-menu"),
  catalogAdvancedView: document.getElementById("catalog-advanced-view"),
  catalogAdvancedContent: document.getElementById("catalog-advanced-content"),
  catalogAdvancedBack: document.getElementById("catalog-advanced-back"),
  catalogToolButtons: document.querySelectorAll("[data-catalog-tool]"),
  sourcesModeButtons: document.querySelectorAll("[data-sources-mode]"),
  sourcesModePanels: document.querySelectorAll("[data-sources-panel]"),
  sourcesFollowedScroll: document.getElementById("request-sources-followed-scroll"),
  sourcesFavoritesScroll: document.getElementById("request-sources-favorites-scroll"),
  favlistBrowserView: document.getElementById("favlist-browser-view"),
  bilikaraSecretModal: document.getElementById("bilikara-secret-modal"),
  bilikaraSecretBackdrop: document.getElementById("bilikara-secret-backdrop"),
  bilikaraSecretClose: document.getElementById("bilikara-secret-close"),
  bilikaraSecretCancel: document.getElementById("bilikara-secret-cancel"),
  bilikaraSecretForm: document.getElementById("bilikara-secret-form"),
  bilikaraSecretInput: document.getElementById("bilikara-secret-input"),
  bilikaraSecretConfirm: document.getElementById("bilikara-secret-confirm"),
  bilikaraSecretMessage: document.getElementById("bilikara-secret-message"),
  developerTagResetModal: document.getElementById("developer-tag-reset-modal"),
  developerTagResetBackdrop: document.getElementById("developer-tag-reset-backdrop"),
  developerTagResetClose: document.getElementById("developer-tag-reset-close"),
  developerTagResetCancel: document.getElementById("developer-tag-reset-cancel"),
  developerTagResetConfirm: document.getElementById("developer-tag-reset-confirm"),
  developerTagResetDeleteMid: document.getElementById("developer-tag-reset-delete-mid"),
  developerTagResetTitle: document.getElementById("developer-tag-reset-title"),
  developerTagResetText: document.getElementById("developer-tag-reset-text"),
  developerTagResetFields: document.getElementById("developer-tag-reset-fields"),
  developerTagResetNote: document.getElementById("developer-tag-reset-note"),
  developerTagResetError: document.getElementById("developer-tag-reset-error"),
  gatchaPanel: document.getElementById("gatcha-panel"),
  gatchaTag: document.getElementById("gatcha-tag"),
  gatchaTitle: document.getElementById("gatcha-title"),
  gatchaStage: document.getElementById("gatcha-stage"),
  gatchaButton: document.getElementById("gatcha-button"),
  gatchaPoolConfigToggle: document.getElementById("gatcha-pool-config-toggle"),
  gatchaMainView: document.getElementById("gatcha-main-view"),
  gatchaConfirmButton: document.getElementById("gatcha-confirm-button"),
  gatchaRetryButton: document.getElementById("gatcha-retry-button"),
  gatchaMessage: document.getElementById("gatcha-message"),
  gatchaPrerequisiteNotices: document.getElementById("gatcha-prerequisite-notices"),
  gatchaLoginNotice: document.getElementById("gatcha-login-notice"),
  gatchaSessionUserNotice: document.getElementById("gatcha-session-user-notice"),
  gatchaInitView: document.getElementById("gatcha-init-view"),
  gatchaDrawingView: document.getElementById("gatcha-drawing-view"),
  gatchaResultView: document.getElementById("gatcha-result-view"),
  gatchaErrorView: document.getElementById("gatcha-error-view"),
  gatchaStateViews: document.querySelectorAll("[data-gatcha-view]"),
  gatchaCandidateTitle: document.getElementById("gatcha-candidate-title"),
  gatchaCandidateCard: document.getElementById("gatcha-candidate-card"),
  searchForm: document.getElementById("search-form"),
  searchQuery: document.getElementById("search-query"),
  searchButton: document.getElementById("search-button"),
  searchMessage: document.getElementById("search-message"),
  searchResults: document.getElementById("search-results"),
  followUpListView: document.getElementById("follow-up-list-view"),
  modalFollowUidForm: document.getElementById("modal-follow-uid-form"),
  modalFollowUidInput: document.getElementById("modal-follow-uid-input"),
  modalAddFollowUidButton: document.getElementById("modal-add-follow-uid-button"),
  followUpGrid: document.getElementById("follow-up-grid"),
  followUpItemsView: document.getElementById("follow-up-items-view"),
  followBrowseBack: document.getElementById("follow-browse-back"),
  followBrowseAvatar: document.getElementById("follow-browse-avatar"),
  followBrowseTitle: document.getElementById("follow-browse-title"),
  followBrowseCount: document.getElementById("follow-browse-count"),
  followSearchForm: document.getElementById("follow-search-form"),
  followSearchQuery: document.getElementById("follow-search-query"),
  followSearchButton: document.getElementById("follow-search-button"),
  followSongResults: document.getElementById("follow-song-results"),
  followBrowseMessage: document.getElementById("follow-browse-message"),
  favlistListView: document.getElementById("favlist-list-view"),
  modalFavlistPullForm: document.getElementById("modal-favlist-pull-form"),
  modalFavlistUidInput: document.getElementById("modal-favlist-uid-input"),
  modalPullFavlistButton: document.getElementById("modal-pull-favlist-button"),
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
  sharedSearchForm: document.getElementById("shared-search-form"),
  sharedSearchQuery: document.getElementById("shared-search-query"),
  sharedSearchButton: document.getElementById("shared-search-button"),
  sharedSearchMessage: document.getElementById("shared-search-message"),
  sharedSearchResults: document.getElementById("shared-search-results"),
  refreshGatchaCacheButton: document.getElementById("refresh-gatcha-cache-button"),
  gatchaUidMessage: document.getElementById("gatcha-uid-message"),
};

const historyExportGuard = window.BilikaraExportGuard.createExportGuard([
  elements.confirmOk,
  elements.confirmSecondary,
]);

function setFormMessage(message, isError = false) {
  if (isError && requiresSessionUsers(message)) {
    showSessionUsersRequiredToast();
    message = "";
    isError = false;
  }
  elements.formMessage.textContent = "";
  elements.formMessage.style.color = "var(--muted)";
  setAppMessage(message, isError);
}

function setRequestActionMessage(message, isError = false) {
  if (isError && requiresSessionUsers(message)) {
    showSessionUsersRequiredToast();
    return;
  }
  setAppMessage(message, isError);
}

function setSearchMessage(message, isError = false) {
  if (!elements.searchMessage) {
    return;
  }
  elements.searchMessage.textContent = message || "";
  elements.searchMessage.classList.toggle("is-error", Boolean(isError));
}

function setMessageForSource(source, message, isError = false) {
  if (isError && requiresSessionUsers(message)) {
    showSessionUsersRequiredToast();
    message = "";
    isError = false;
  }
  if (isError) {
    setAppMessage(message, true);
    message = "";
    isError = false;
  }
  if (source === "search") {
    setSearchMessage(message, isError);
    return;
  }
  if (source === "shared") {
    setSharedSearchMessage(message, isError);
    return;
  }
  if (source === "modalFollow") {
    setFollowBrowseMessage(message, isError);
    return;
  }
  if (source === "modalFavlist") {
    setFavlistBrowseMessage(message, isError);
    return;
  }
  if (source === "modalBrowse") {
    const msgElements = elements.requestWorkspace?.querySelectorAll(".tag-browser-message");
    if (msgElements && msgElements.length > 0) {
      msgElements.forEach((el) => {
        el.textContent = message || "";
        el.classList.toggle("is-error", Boolean(isError));
      });
    }
    return;
  }
  if (source === "gatcha") {
    setGatchaMessage(message, isError);
    return;
  }
  // Default fallback (e.g. "history" or others)
  setFormMessage(message, isError);
}

function recordHostDiagnosticError(key, code) {
  const catalog = state.translations?.en || state.translations?.zh;
  if (!catalog || typeof key !== "string" || key.length > 96 || !Object.prototype.hasOwnProperty.call(catalog, key)) return;
  const knownCode = typeof code === "string" && code.length <= 64 && (
    [`cast.error.${code}`, `ktv.error.${code}`, code.replace(/^(purek|ktv)_/, "$1.error.")].some(
      candidate => candidate !== code && Object.prototype.hasOwnProperty.call(catalog, candidate))
    || ["qr_open_failed","network_switch_permission","network_switch_unsupported","purek_output_backend_unavailable",
      "cast_native_output_active","purek_native_output_active",
      "diagnostics_busy","diagnostics_clipboard_too_large","diagnostics_share_unavailable","diagnostics_copy_unavailable"].includes(code));
  const recent = state.recentDiagnosticErrors;
  recent.push({key, code:knownCode ? code : null});
  if (recent.length > 20) recent.shift();
}

function setAppMessage(message, isError = false, key = null, code = null) {
  if (isError && message === "This action requires the desktop application.") message = t("error.desktop");
  if (String(message).includes("下载需要登录 Bilibili")) message = localizedCacheMessage(message);
  if (!elements.appToast) {
    return;
  }
  if (isError && message) {
    // Older toast producers pass translated text only. Resolve an exact, unique
    // catalog value; free text, parameters and ambiguous messages stay private.
    if (!key) {
      const catalog = state.translations?.[state.language] || state.translations?.zh || {};
      const matches = Object.keys(catalog).filter(candidate => catalog[candidate] === message);
      if (matches.length === 1) key = matches[0];
    }
    recordHostDiagnosticError(key, code);
  }
  if (state.appToastTimer) {
    window.clearTimeout(state.appToastTimer);
    state.appToastTimer = null;
  }
  elements.appToast.textContent = message || "";
  elements.appToast.classList.toggle("is-error", Boolean(isError));
  elements.appToast.classList.toggle("hidden", !message);
  if (message) {
    state.appToastTimer = window.setTimeout(() => {
      elements.appToast.classList.add("hidden");
      state.appToastTimer = null;
    }, isError ? 5200 : 3200);
  }
}

function fullscreenRequestNotice() {
  return state.fullscreenRequestNotice || (state.fullscreenRequestNotice = window.BilikaraIncomingRequest.create(
    elements.fullscreenRequestToast, t,
  ));
}

function hideFullscreenRequestToast() {
  fullscreenRequestNotice().hide();
}

function showFullscreenRequestToast(title) {
  if (!isAudiencePlayerSurface()) return;
  fullscreenRequestNotice().show({
    key: `${Date.now()}:${title}`, title, expiresAt: Date.now() + fullscreenRequestToastMs,
  });
}

function maybeShowIncomingRequestToast(previousData, nextData) {
  const item = window.BilikaraIncomingRequest?.newestAddition(previousData, nextData);
  if (!item) {
    // A composited cast also needs its card labels once it starts; the
    // overlay post is deduplicated.
    publishCastOverlay();
    return;
  }
  const title = item.display_title || item.title || t("toast.incomingRequest");
  state.presentationIncomingRequest = {
    key: `${nextData.state_revision}:${item.id}`,
    title,
    expiresAt: Date.now() + fullscreenRequestToastMs,
  };
  if (isAudiencePlayerSurface()) fullscreenRequestNotice().show(state.presentationIncomingRequest);
  publishPresentationOutputState();
  publishCastOverlay();
}

// A composited cast re-encodes the receiver's video under the same notices
// the Audience window shows. Rust rasterizes this display-ready model and
// expires entries itself; only content changes are posted.
function castCompositedActive() {
  const output = state.data?.media_output;
  return output?.picture === "composited" && output.target === "purek";
}
function castOverlayText(value, max) {
  return String(value ?? "").replace(/[\u0000-\u001f\u007f]/g, " ").slice(0, max);
}
function publishCastOverlay() {
  if (!castCompositedActive()) {
    state.castOverlayPosted = "";
    return;
  }
  const now = Date.now();
  const toast = state.presentationIncomingRequest;
  const entries = state.presentationActionFeedback?.entries || [];
  const body = JSON.stringify({
    toast: toast && toast.expiresAt > now ? {
      key: castOverlayText(toast.key, 200), label: castOverlayText(t("toast.incomingRequest"), 40),
      title: castOverlayText(toast.title, 300), expires_at: Math.round(toast.expiresAt),
    } : null,
    feedback: entries.filter(entry => entry.expiresAt > now).slice(-2).map(entry => ({
      key: castOverlayText(entry.key, 200),
      label: castOverlayText(t(`presentation.feedback.${entry.kind}`), 40),
      value: castOverlayText(entry.kind === "muted" ? "" : entry.kind === "delay-lock"
        ? t(`presentation.feedback.${entry.value}`) : entry.value, 40),
      expires_at: Math.round(entry.expiresAt),
    })),
    // Text of the TV's own cards (next song, waiting, paused) in this UI's language.
    labels: Object.fromEntries(["next", "later", "requester", "countdown", "waiting", "caching", "paused", "failed", "finished"]
      .map(key => [key, castOverlayText(t(`cast.tv.${key}`), 40)])),
  });
  if (body === state.castOverlayPosted) return;
  state.castOverlayPosted = body;
  void apiPost("/api/cast/overlay", JSON.parse(body), { timeoutMs: 5000 })
    .catch(() => { state.castOverlayPosted = ""; });
}

function renderPresentationFeedback() {
  const feedback = window.BilikaraPresentationFeedback;
  if (!feedback || !elements.presentationFeedback) return;
  const next = feedback.snapshot(state.data);
  const previous = state.presentationFeedbackSnapshot;
  const changes = feedback.changes(previous, next);
  state.presentationFeedbackSnapshot = next;
  const dualScreen = state.presentationSession?.mode === "localDualScreen"
    && ["activating", "active"].includes(state.presentationSession.phase);
  if (!state.presentationFeedbackView) state.presentationFeedbackView = feedback.create(elements.presentationFeedback, t);
  if (previous && (previous.session !== next.session || previous.item !== next.item)) {
    state.presentationFeedbackView.hide();
    state.presentationActionFeedback = null;
  }
  if (!isAudiencePlayerSurface() && !dualScreen && !castCompositedActive()) {
    state.presentationFeedbackView.hide();
    state.presentationActionFeedback = null;
    return;
  }
  if (!changes.length) {
    if (isAudiencePlayerSurface()) state.presentationFeedbackView.show(state.presentationActionFeedback);
    return;
  }
  showPresentationOperationFeedback(changes);
}

function showPresentationOperationFeedback(changes) {
  const feedback = window.BilikaraPresentationFeedback;
  const dualScreen = state.presentationSession?.mode === "localDualScreen"
    && ["activating", "active"].includes(state.presentationSession.phase);
  if (!feedback || !elements.presentationFeedback
    || (!isAudiencePlayerSurface() && !dualScreen && !castCompositedActive())) return;
  const notices = (Array.isArray(changes) ? changes : [changes]).map(change => ({
    ...change,
    key: `${state.presentationOutputSenderId}:${state.presentationFeedbackSequence = (state.presentationFeedbackSequence || 0) + 1}`,
    expiresAt: Date.now() + feedback.durationMs,
  }));
  state.presentationActionFeedback = feedback.recent(state.presentationActionFeedback, notices);
  if (!state.presentationFeedbackView) state.presentationFeedbackView = feedback.create(elements.presentationFeedback, t);
  if (isAudiencePlayerSurface()) state.presentationFeedbackView.show(state.presentationActionFeedback);
  publishPresentationOutputState();
  publishCastOverlay();
}

function confirmPresentationPlaybackFeedback(session) {
  if (session.presentationFeedbackPlayPending
    && isCurrentHostPlaybackSession(session, session.video, session.audio)
    && hostPlaybackSessionObservedPlaying(session, session.video, session.audio)) {
    session.presentationFeedbackPlayPending = false;
    showPresentationOperationFeedback({ kind: session.presentationFeedbackPlayKind || "play", value: "" });
    session.presentationFeedbackPlayKind = null;
  }
}

function requesterBadgeText(requesterName) {
  const normalized = String(requesterName || "").trim();
  return normalized ? t("request.requesterBadge", { name: normalized }) : "";
}

function setTextContent(element, value) {
  if (!element) {
    return;
  }
  const nextValue = String(value ?? "");
  if (element.textContent !== nextValue) {
    element.textContent = nextValue;
  }
}

function setClassToggle(element, className, force) {
  if (!element) {
    return;
  }
  const shouldHaveClass = Boolean(force);
  if (element.classList.contains(className) !== shouldHaveClass) {
    element.classList.toggle(className, shouldHaveClass);
  }
}

function setElementAttribute(element, name, value) {
  if (!element) {
    return;
  }
  const nextValue = String(value ?? "");
  if (element.getAttribute(name) !== nextValue) {
    element.setAttribute(name, nextValue);
  }
}

function setElementTitle(element, value) {
  if (!element) {
    return;
  }
  const nextValue = String(value ?? "");
  if (element.title !== nextValue) {
    element.title = nextValue;
  }
}

function normalizeLanguage(value) {
  return ["zh", "en", "ja"].includes(value) ? value : "zh";
}

function t(key, values = {}) {
  const normalizedKey = String(key || "");
  const active = state.translations?.[state.language] || {};
  const fallback = state.translations?.zh || {};
  let text = active[normalizedKey] || fallback[normalizedKey] || normalizedKey;
  Object.entries(values || {}).forEach(([name, value]) => {
    text = text.split(`{${name}}`).join(String(value ?? ""));
  });
  return text;
}

function htmlT(key, values = {}) {
  return escapeHtml(t(key, values));
}

function activeLocale() {
  if (state.language === "ja") {
    return "ja-JP";
  }
  if (state.language === "en") {
    return "en-US";
  }
  return "zh-CN";
}

function applyStaticI18n(root = document) {
  root.querySelectorAll("[data-i18n]").forEach((node) => {
    setTextContent(node, t(node.dataset.i18n));
  });
  root.querySelectorAll("[data-i18n-placeholder]").forEach((node) => {
    node.setAttribute("placeholder", t(node.dataset.i18nPlaceholder));
  });
  root.querySelectorAll("[data-i18n-title]").forEach((node) => {
    setElementTitle(node, t(node.dataset.i18nTitle));
  });
  root.querySelectorAll("[data-i18n-aria-label]").forEach((node) => {
    setElementAttribute(node, "aria-label", t(node.dataset.i18nAriaLabel));
  });
  root.querySelectorAll("[data-i18n-alt]").forEach((node) => {
    setElementAttribute(node, "alt", t(node.dataset.i18nAlt));
  });
  document.title = t("document.title");
  root.querySelectorAll("[data-duration-seconds]").forEach((node) => {
    const seconds = Number(node.dataset.durationSeconds);
    node.textContent = seconds > 0 ? t("player.durationSeconds", { seconds }) : t("player.durationUnknown");
  });
  root.querySelectorAll("[data-rating-score]").forEach((node) => {
    node.setAttribute("aria-label", t("rating.scoreAria", { score: Number(node.dataset.ratingScore) }));
  });
  document.documentElement.lang = state.language === "ja" ? "ja" : state.language === "en" ? "en" : "zh-CN";
}

function announceStaticI18n() {
  document.dispatchEvent(new CustomEvent("bilikara:i18n", {
    detail: {
      language: state.language,
      messages: {
        ...(state.translations?.zh || {}),
        ...(state.translations?.[state.language] || {}),
      },
    },
  }));
}

function renderLanguageSwitch() {
  elements.languageSwitch?.querySelectorAll("button[data-language]").forEach((button) => {
    button.classList.toggle("active", button.dataset.language === state.language);
  });
}

function invalidateLanguageSensitiveRenderCache() {
  state.lastPollRenderSignature = "";
  state.requesterSelectRenderSignature = "";
  state.sessionUsersRenderSignature = "";
  state.playerFullscreenButtonRenderSignature = "";
  state.followBrowseRenderSignature = "";
  state.favlistBrowseRenderSignature = "";
  state.gatchaUidFaceRenderSignature = "";
  state.currentTitleRenderSignature = "";
  state.remoteAccessRenderSignature = "";
  state.listHeaderRenderSignature = "";
  state.cacheSettingsRenderSignature = "";
  state.bbdownLoginRenderSignature = "";
  state.cachePolicyControlRenderSignature = "";
  state.queueCurrentRenderSignature = "";
  state.playlistEmptyRenderSignature = "";
  state.historyRenderSignature = "";
  state.audioVariantBarRenderSignature = "";
  state.volumeControlsRenderSignature = "";
  state.playedSessionsLoaded = false;
}

function setLanguage(language) {
  const nextLanguage = normalizeLanguage(language);
  if (state.language === nextLanguage) {
    renderLanguageSwitch();
    return;
  }
  state.language = nextLanguage;
  writeLocalPreference(storageKeys.language, nextLanguage);
  publishHostAppearance();
  invalidateLanguageSensitiveRenderCache();
  applyStaticI18n();
  announceStaticI18n();
  renderLanguageSwitch();
  render();
  if (state.catalogAdvancedTool === "maintenance") {
    renderMaintenanceView();
  }
}

function applyTheme(theme) {
  const nextTheme = normalizeTheme(theme);
  state.theme = nextTheme;
  document.documentElement.setAttribute("data-theme", nextTheme);
  writeLocalPreference(storageKeys.theme, nextTheme);
  publishHostAppearance();
  renderThemeSwitch();
  syncNativeWindowTheme();
  // The audience output follows the theme even while the Host stays idle.
  publishPresentationOutputState();
}

function publishHostAppearance() {
  // WebKit does not consistently deliver storage events to secondary windows.
  // This UI-only message has no backend state or network traffic.
  try {
    if (typeof window.BroadcastChannel !== "function") return;
    const channel = new window.BroadcastChannel("bilikara-host-appearance");
    try {
      channel.postMessage({ theme: state.theme, language: state.language });
    } finally {
      channel.close();
    }
  } catch { /* The storage listener remains available where channels are not. */ }
}

function syncNativeWindowTheme() {
  const invoke = tauriInvoke();
  if (typeof invoke !== "function") return;
  const style = getComputedStyle(document.documentElement);
  void invoke("set_window_chrome_theme", {
    theme: state.theme,
    background: style.getPropertyValue("--bg-middle").trim(),
    foreground: style.getPropertyValue("--ink").trim(),
  }).catch(() => {});
}

function normalizeTheme(theme) {
  return theme === "dark" || theme === "blue" ? theme : "light";
}

function renderThemeSwitch() {
  elements.themeSwitch?.querySelectorAll("button[data-theme]").forEach((button) => {
    button.classList.toggle("active", button.dataset.theme === state.theme);
  });
}

async function loadTranslations() {
  state.language = normalizeLanguage(readLocalString(storageKeys.language, state.language));
  let languageLoadFailed = false;
  if (window.BilikaraHostLanguage) {
    try { state.language = await window.BilikaraHostLanguage.load(); }
    catch { languageLoadFailed = true; }
  }
  try {
    const response = await fetchHostApi("/i18n.json", { cache: "no-store" });
    if (!response.ok) {
      throw new Error(`HTTP ${response.status}`);
    }
    const payload = await response.json();
    state.translations = payload?.languages || {};
  } catch {
    state.translations = {
      zh: {
        "top.language": "语言",
        "top.mobileRemote": "手机点歌",
        "remote.qrLoading": "正在生成二维码...",
        "player.empty": "把 Bilibili 视频链接加入点歌列表后，这里会开始播放。",
        "player.startPlayback": "开始播放",
        "player.waitingToStart": "音视频准备中…",
        "backup.previousSessionTag": "上一场",
        "backup.previousSessionDetected": "检测到上一场记录，共 {count} 首。",
        "backup.continuePreviousSession": "继续上一场",
        "backup.previousSessionContinued": "已继续上一场。",
        "backup.previousSessionUnavailable": "上一场记录已不可用。",
        "gatcha.adding": "处理中",
      },
    };
  }
  state.translationsLoaded = true;
  applyStaticI18n();
  announceStaticI18n();
  renderLanguageSwitch();
  if (languageLoadFailed) setAppMessage(t("settings.languageLoadFailed"), true);
}

const rowMenuAnimations = new WeakMap();
let rowMenuGeometryObserver = null;
let observedRowMenu = null;
let rowMenuGeometryFrame = null;

function positionPhoneRowMenu(menu) {
  const properties = ["--row-menu-x", "--row-menu-y", "--row-menu-max-width", "--row-menu-max-height"];
  if (!globalThis.BilikaraHostLayout?.isPortrait?.()) {
    properties.forEach(name => menu.style.removeProperty(name));
    return;
  }
  const card = menu.closest(".song-item, .history-item");
  const trigger = card?.querySelector('[data-action="toggle-menu"]');
  if (!card || !trigger) return;
  const anchor = trigger.getBoundingClientRect(), row = card.getBoundingClientRect();
  const viewport = window.visualViewport;
  const viewportLeft = viewport?.offsetLeft || 0, viewportTop = viewport?.offsetTop || 0;
  const style = getComputedStyle(menu);
  const inset = parseFloat(style.getPropertyValue("--row-menu-inset"));
  const gap = parseFloat(style.getPropertyValue("--row-menu-anchor-gap"));
  const padding = parseFloat(style.paddingLeft);
  const left = Math.max(viewportLeft + inset, row.left + padding);
  const right = Math.min(anchor.left - gap, row.right - padding, viewportLeft + (viewport?.width || innerWidth) - inset);
  const top = viewportTop + inset;
  const dock = document.getElementById("android-host-dock")?.getBoundingClientRect();
  const bottom = Math.min(viewportTop + (viewport?.height || innerHeight) - inset,
    dock && dock.height ? dock.top - inset : Infinity);
  const set = (name, value) => {
    const next = `${Math.max(0, value).toFixed(2)}px`;
    if (menu.style.getPropertyValue(name) !== next) menu.style.setProperty(name, next);
  };
  set("--row-menu-max-width", right - left);
  set("--row-menu-max-height", bottom - top);
  // Use the untransformed border box while an entry/exit animation is active.
  set("--row-menu-x", Math.max(left, right - menu.offsetWidth));
  set("--row-menu-y", Math.max(top, Math.min((anchor.top + anchor.bottom - menu.offsetHeight) / 2, bottom - menu.offsetHeight)));
}

function scheduleRowMenuGeometry() {
  if (!observedRowMenu || rowMenuGeometryFrame !== null) return;
  rowMenuGeometryFrame = requestAnimationFrame(() => {
    rowMenuGeometryFrame = null;
    if (observedRowMenu?.isConnected && !observedRowMenu.inert) positionPhoneRowMenu(observedRowMenu);
  });
}

function setRowMenuVisible(menu, visible) {
  const previous = rowMenuAnimations.get(menu);
  if (!visible && previous && menu.inert) return;
  const visual = previous ? getComputedStyle(menu) : null;
  const from = visual ? { opacity: visual.opacity, transform: visual.transform } : null;
  previous?.cancel();
  rowMenuAnimations.delete(menu);
  if (visible) {
    menu.classList.remove("hidden");
    positionPhoneRowMenu(menu);
    observedRowMenu = menu;
    rowMenuGeometryObserver?.disconnect();
    if (typeof ResizeObserver === "function") {
      if (!rowMenuGeometryObserver) rowMenuGeometryObserver = new ResizeObserver(scheduleRowMenuGeometry);
      rowMenuGeometryObserver.observe(menu);
      const card = menu.closest(".song-item, .history-item");
      if (card) rowMenuGeometryObserver.observe(card);
    }
  } else if (observedRowMenu === menu) {
    rowMenuGeometryObserver?.disconnect();
    observedRowMenu = null;
  }
  const animate = globalThis.BilikaraHostLayout?.isPortrait?.()
    && !hostWorkspaceReducedMotion() && typeof menu.animate === "function";
  if (!animate || (!visible && menu.classList.contains("hidden"))) {
    menu.classList.toggle("hidden", !visible);
    menu.inert = false;
    return;
  }
  menu.classList.remove("hidden");
  menu.inert = !visible;
  const transform = getComputedStyle(menu).transform;
  const base = transform === "none" ? "" : transform;
  const rest = { opacity: 1, transform: `${base} translateX(0px)` };
  const away = { opacity: 0, transform: `${base} translateX(6px)` };
  const animation = menu.animate([from || (visible ? away : rest), visible ? rest : away], {
    duration: visible ? 160 : 120, easing: "ease-out",
  });
  rowMenuAnimations.set(menu, animation);
  animation.onfinish = () => {
    if (rowMenuAnimations.get(menu) !== animation) return;
    menu.classList.toggle("hidden", !visible);
    menu.inert = false;
    rowMenuAnimations.delete(menu);
    animation.cancel();
  };
}

function closeOpenMenus({ restoreFocus = false } = {}) {
  const trigger = state.openRowMenuTrigger;
  let closed = false;
  document.querySelectorAll(".menu-content").forEach((menu) => {
    if (!menu.classList.contains("hidden")) {
      closed = true;
    }
    setRowMenuVisible(menu, false);
    menu.closest(".song-actions-wrap, .history-actions-wrap")
      ?.querySelector('[data-action="toggle-menu"]')
      ?.setAttribute("aria-expanded", "false");
  });
  state.openRowMenuTrigger = null;
  if (
    restoreFocus
    && trigger?.isConnected
    && !trigger.closest("[hidden], [inert]")
  ) {
    trigger.focus({ preventScroll: true });
  }
  return closed;
}

function selectedRequesterName() {
  return String(elements.requesterSelect?.value || "").trim();
}

function hasSessionUsers() {
  return Array.isArray(state.data?.session_users) && state.data.session_users.length > 0;
}

function requiresSessionUsers(message) {
  const normalized = String(message || "").trim();
  return normalized === "请先在服务端添加本场 KTV 用户"
    || normalized === t("session.requireUsers");
}

function showSessionUsersRequiredToast() {
  [
    elements.formMessage,
    elements.searchMessage,
    elements.sharedSearchMessage,
    elements.followBrowseMessage,
    elements.favlistBrowseMessage,
    elements.gatchaMessage,
  ].forEach((messageElement) => {
    if (!messageElement) {
      return;
    }
    messageElement.textContent = "";
    messageElement.classList.remove("is-error");
  });
  if (elements.formMessage) {
    elements.formMessage.style.color = "var(--muted)";
  }
  state.gatchaMessage = "";
  state.gatchaMessageIsError = false;
  setAppMessage(t("session.requireUsers"), true);
}

function validatedRequesterNameForAdd(showMessage = setFormMessage) {
  if (!hasSessionUsers()) {
    showSessionUsersRequiredToast();
    return "";
  }
  const requesterName = selectedRequesterName();
  if (!requesterName) {
    showMessage(t("session.requireRequester"), true);
    return "";
  }
  return requesterName;
}

function createClientId() {
  if (window.crypto && typeof window.crypto.randomUUID === "function") {
    return window.crypto.randomUUID();
  }
  return `client-${Date.now()}-${Math.random().toString(16).slice(2)}`;
}

function fullscreenElement() {
  return document.fullscreenElement || document.webkitFullscreenElement || null;
}

function isWebKitPlaybackRuntime() {
  if (typeof navigator === "undefined" || !navigator.userAgent) {
    return false;
  }
  const ua = navigator.userAgent;
  const hasWebKit = /AppleWebKit/i.test(ua);
  const hasChromium = /Chrome|Chromium|Edg/i.test(ua);
  return hasWebKit && !hasChromium;
}

function isTauriWebKitRuntime() {
  return Boolean(window.__TAURI__) && isWebKitPlaybackRuntime();
}

function isAndroidNativePlaybackRuntime() {
  return typeof document !== "undefined"
    && document.documentElement?.dataset?.nativeHost === "true"
    && document.documentElement?.dataset?.hostPlatform === "android"
    && typeof navigator !== "undefined"
    && /Android/i.test(navigator.userAgent || "");
}

function clearSplitAudioClockRecovery(session = state.hostPlaybackSession) {
  if (!session) {
    return;
  }
  if (session.audioClockRecoveryFrame != null) {
    window.cancelAnimationFrame(session.audioClockRecoveryFrame);
    session.audioClockRecoveryFrame = null;
  }
  session.audioClockRecovering = false;
}

function clearWebKitAudioStarvationTimer(session = state.hostPlaybackSession) {
  if (!session?.audioStarvationTimer) {
    return;
  }
  window.clearTimeout(session.audioStarvationTimer);
  session.audioStarvationTimer = null;
}

function isPlayerPanelFullscreen() {
  return fullscreenElement() === elements.playerPanel
    || Boolean(elements.playerPanel?.classList.contains("is-tauri-fullscreen"));
}

function isAudiencePlayerSurface() {
  return isPlayerPanelFullscreen();
}

function iosPlayerFullscreenPlatform() {
  return document.documentElement?.dataset?.nativeHost === "true"
    && document.documentElement?.dataset?.hostPlatform === "ios"
    && window.BilikaraIosPlatform?.available?.() === true
    && typeof window.BilikaraIosPlatform.setPlayerFullscreen === "function"
    ? window.BilikaraIosPlatform : null;
}

function supportsPlayerFullscreen() {
  if (iosPlayerFullscreenPlatform() || typeof tauriInvoke() === "function") {
    return Boolean(elements.playerPanel);
  }
  return Boolean(
    elements.playerPanel
    && (
      typeof elements.playerPanel.requestFullscreen === "function"
      || typeof elements.playerPanel.webkitRequestFullscreen === "function"
    )
    && (
      typeof document.exitFullscreen === "function"
      || typeof document.webkitExitFullscreen === "function"
    ),
  );
}

function canTogglePlayerFullscreen() {
  if (state.playerFullscreenTransitioning || presentationCompositionActive()) {
    return false;
  }
  const item = state.data?.current_item;
  const playable = Boolean(item);
  return state.presentationSession.phase === "inactive"
    && supportsPlayerFullscreen()
    && (Boolean(playable) || isPlayerPanelFullscreen());
}

function tauriInvoke(capability = "desktop") {
  if (capability === "presentation" && (window.BilikaraNativePresentation || window.BilikaraAndroidPresentation)) return (window.BilikaraNativePresentation || window.BilikaraAndroidPresentation).invoke;
  if (typeof document !== "undefined" && document.documentElement?.dataset?.nativeHost === "true" && document.documentElement?.dataset?.hostPlatform !== "desktop") return null;
  return window.__TAURI__?.core?.invoke || null;
}

function syncApplicationRestartAvailability() {
  const available = typeof tauriInvoke() === "function";
  elements.applicationRestartRow?.classList.toggle("hidden", !available);
  elements.applicationRestartRow?.setAttribute("aria-hidden", available ? "false" : "true");
  if (elements.applicationRestartButton) {
    elements.applicationRestartButton.disabled = !available || state.applicationRestartInFlight;
    if (state.applicationRestartInFlight) {
      elements.applicationRestartButton.setAttribute("aria-busy", "true");
    } else {
      elements.applicationRestartButton.removeAttribute("aria-busy");
    }
  }
  return available;
}

async function restartApplication() {
  const invoke = tauriInvoke();
  if (typeof invoke !== "function") {
    throw new Error(t("service.restartApplicationFailed"));
  }
  if (state.applicationRestartInFlight) {
    return false;
  }
  state.applicationRestartInFlight = true;
  syncApplicationRestartAvailability();
  try {
    await invoke("restart_application");
    return true;
  } catch {
    state.applicationRestartInFlight = false;
    syncApplicationRestartAvailability();
    throw new Error(t("service.restartApplicationFailed"));
  }
}

function isTauriCommandNotFoundError(error) {
  const msg = (
    typeof error === "string"
      ? error
      : error && typeof error.message === "string"
        ? error.message
        : ""
  ).toLowerCase();

  if (!msg.includes("save_backend_download")) {
    return false;
  }

  const patterns = [
    /command\s+['"]?save_backend_download['"]?\s+not\s+found/,
    /unknown\s+command\s+['"]?save_backend_download['"]?/,
  ];
  return patterns.some((re) => re.test(msg));
}

async function saveTauriBackendDownload(path, body = null, fallback = t("history.exportFailed"), extraContext = {}) {
  if (!window.__TAURI__) {
    return null;
  }
  const invoke = tauriInvoke();
  const exportDownload = window.BilikaraExportDownload;
  if (typeof invoke !== "function") {
    return null;
  }
  const startTime = Date.now();
  const surface = extraContext.surface || "host";
  let parsedFormat = extraContext.format || null;
  let parsedSource = extraContext.source || null;
  let parsedPageSize = extraContext.pageSize || null;
  if (path && typeof path === "string" && path.includes("?")) {
    try {
      const dummyUrl = new URL(path, "http://bilikara.invalid");
      if (!parsedFormat && dummyUrl.searchParams.has("format")) {
        parsedFormat = dummyUrl.searchParams.get("format");
      }
      if (!parsedSource && dummyUrl.searchParams.has("source")) {
        parsedSource = dummyUrl.searchParams.get("source");
      }
      if (!parsedPageSize && dummyUrl.searchParams.has("page_size")) {
        parsedPageSize = Number(dummyUrl.searchParams.get("page_size")) || null;
      }
    } catch {
      // Ignore URL parsing errors.
    }
  }

  let result;
  try {
    result = await invoke("save_backend_download", {
      request: {
        path,
        body,
        clientId: state.clientId,
      },
    });
  } catch (error) {
    const isNotFound = exportDownload?.isTauriCommandNotFoundError
      ? exportDownload.isTauriCommandNotFoundError(error)
      : isTauriCommandNotFoundError(error);
    if (isNotFound) {
      return null;
    }
    const errMessage = exportDownload
      ? exportDownload.normalizedErrorMessage(error, fallback)
      : String(error || fallback);
    if (exportDownload?.recordExportDiagnostic) {
      exportDownload.recordExportDiagnostic({
        timestamp: new Date().toISOString(),
        surface,
        runtime: "tauri",
        format: parsedFormat,
        source: parsedSource,
        pageSize: parsedPageSize,
        stage: "invoke",
        status: "failed",
        errorCode: "INVOKE_REJECTED",
        errorMessage: errMessage,
        elapsedMs: Date.now() - startTime,
      });
    }
    throw new Error(errMessage);
  }

  const isValidResult = exportDownload?.isValidNativeDownloadResult
    ? exportDownload.isValidNativeDownloadResult(result)
    : false;

  if (!isValidResult) {
    const errMessage = exportDownload
      ? exportDownload.normalizedErrorMessage(null, fallback)
      : String(fallback || "");
    if (exportDownload?.recordExportDiagnostic) {
      exportDownload.recordExportDiagnostic({
        timestamp: new Date().toISOString(),
        surface,
        runtime: "tauri",
        format: parsedFormat,
        source: parsedSource,
        pageSize: parsedPageSize,
        stage: "validate_native_result",
        status: "failed",
        errorCode: "MALFORMED_NATIVE_RESULT",
        errorMessage: errMessage,
        elapsedMs: Date.now() - startTime,
      });
    }
    throw new Error(errMessage);
  }

  if (exportDownload?.recordExportDiagnostic) {
    exportDownload.recordExportDiagnostic({
      timestamp: new Date().toISOString(),
      surface,
      runtime: "tauri",
      format: result.format || parsedFormat,
      source: result.source || parsedSource,
      pageSize: result.pageSize || parsedPageSize,
      stage: result.stage || null,
      status: result.status || null,
      httpStatus: result.httpStatus || null,
      contentType: result.contentType || null,
      bytes: result.bytes || null,
      filenameExtension: result.filenameExtension || null,
      elapsedMs: typeof result.elapsedMs === "number" ? result.elapsedMs : (Date.now() - startTime),
      stageTimings: result.stageTimings || null,
      errorCode: result.errorCode || null,
      errorMessage: result.errorMessage || null,
    });
  }

  if (!exportDownload || typeof exportDownload.nativeDownloadStatus !== "function") {
    throw new Error(exportDownload ? exportDownload.normalizedErrorMessage(null, fallback) : fallback);
  }

  return exportDownload.nativeDownloadStatus(result, fallback);
}

async function setTauriWindowFullscreen(enabled) {
  const fullscreen = Boolean(enabled);
  const invoke = tauriInvoke();
  if (typeof invoke !== "function") {
    return false;
  }
  try {
    await invoke("set_window_fullscreen", { fullscreen });
    return true;
  } catch {
    return false;
  }
}

function presentationSceneApi() {
  return window.BilikaraPresentationScene || null;
}

function presentationRendererApi() {
  return window.BilikaraPresentationRenderer || null;
}

function presentationCacheStatusForItem(item) {
  if (!item) {
    return "";
  }
  // Transition labels/order stay fixed, but cache state follows fresh snapshots
  // of the same song incarnation rather than the currently playing song.
  const identity = String(item.item_incarnation_id || item.id || "");
  const playlist = Array.isArray(state.data?.playlist) ? state.data.playlist : [];
  const latest = [state.data?.current_item, ...playlist].find((candidate) => (
    identity && String(candidate?.item_incarnation_id || candidate?.id || "") === identity
  ));
  return String((latest || item).cache_status || "");
}

function presentationOverlayModel() {
  const playlist = Array.isArray(state.data?.playlist) ? state.data.playlist : [];
  const primaryItem = state.localAdvanceOverlayPrimaryItem || playlist[0] || null;
  const followItems = Array.isArray(state.localAdvanceOverlayFollowItems)
    ? state.localAdvanceOverlayFollowItems
    : playlist.slice(1);
  const visible = state.localAdvanceDelayDeadline > 0;
  const totalCount = Number.isFinite(state.localAdvanceOverlayTotalCount)
    ? Number(state.localAdvanceOverlayTotalCount)
    : (state.data?.current_item ? 1 : 0) + playlist.length;
  const visibleRows = followItems.slice(0, localAdvanceOverlayMaxRows);
  const remainingCount = Math.max(0, followItems.length - visibleRows.length);
  return {
    visible,
    heading: t("player.upNext"),
    countdownLabel: t("player.advanceCountdown"),
    deadline: Number(state.localAdvanceDelayDeadline || 0),
    durationMs: Number(state.localAdvanceOverlayDurationMs || 0),
    title: delayOverlayTitleForItem(primaryItem, t("player.prepareNext")),
    requester: primaryItem?.requester_name || "—",
    duration: formatDurationSeconds(durationSecondsForItem(primaryItem)),
    cacheStatus: presentationCacheStatusForItem(primaryItem),
    queueHeading: t("player.followingQueue"),
    rows: visibleRows.map((item) => ({
      title: delayOverlayTitleForItem(item),
      requester: item?.requester_name || "—",
      duration: formatDurationSeconds(durationSecondsForItem(item)),
      cacheStatus: presentationCacheStatusForItem(item),
    })),
    emptyText: visibleRows.length ? "" : t("player.followingQueueEmpty"),
    remainingText: remainingCount > 0 ? t("player.remainingQueue", { count: remainingCount }) : "",
    totalText: t("player.totalSongs", { count: totalCount }),
  };
}

function currentPresentationScene() {
  const currentItem = state.data?.current_item || null;
  const mountedVideo = activePrimaryVideoElement();
  const nativeOutput=state.data?.media_output?.target === "native";
  const videoUrl = nativeOutput ? state.nativeOutputPreview?.url() || "" : selectedVideoUrlForItem(currentItem)
    || String(mountedVideo?.currentSrc || mountedVideo?.src || "");
  const sceneKey = JSON.stringify({
    generation: state.presentationSession.generation,
    item: currentItem?.id || "",
    nativePeriod:nativeOutput?state.nativeOutputPreview?.period():null,
    nativeSurface: !nativeOutput && NATIVE_AUDIENCE_ENGINES.includes(state.hostPlaybackSession?.engine),
    title: currentItem?.display_title || currentItem?.title || "",
    theme: state.theme,
    language: state.language,
  });
  if (sceneKey !== state.presentationSceneKey) {
    state.presentationSceneKey = sceneKey;
    state.presentationSceneRevision += 1;
  }
  const candidate = {
    generation: state.presentationSession.generation,
    revision: state.presentationSceneRevision,
    currentItemIdentity: String(currentItem?.id || ""),
    title: String(currentItem?.display_title || currentItem?.title || ""),
    videoUrl,
    nativeOutput,
    nativeOutputPeriod:nativeOutput?state.nativeOutputPreview?.period():null,
    nativeSurface: !nativeOutput && NATIVE_AUDIENCE_ENGINES.includes(state.hostPlaybackSession?.engine),
    displayMetadata: {
      requester: String(currentItem?.requester_name || ""),
      duration: formatDurationSeconds(durationSecondsForItem(currentItem)),
      detail: String(currentItem?.owner_name || ""),
      cacheStatus: String(currentItem?.cache_status || ""),
      cacheDetail: hostCacheDetailTextForItem(currentItem),
      cacheProgress: cacheProgressPercentForItem(currentItem),
    },
    theme: state.theme,
    language: state.language,
    overlay: presentationOverlayModel(),
  };
  return presentationSceneApi()?.normalizePresentationScene(candidate) || candidate;
}

function renderCurrentPresentationScene() {
  const renderer = presentationRendererApi();
  if (!renderer || !elements.playerFrame) {
    return;
  }
  renderer.renderScene(elements.playerFrame, currentPresentationScene(), {
    compact: !isPlayerPanelFullscreen(),
    showDownloadProgress: isPlayerPanelFullscreen(),
    manageVisibility: false,
    now: Date.now(),
  });
}

function presentationSyncApi() {
  return window.BilikaraPresentationSync || null;
}

const presentationOutputClockIntervalMs = 250;
const presentationOutputHeartbeatMs = 1000;

function stopPresentationOutputHeartbeat() {
  if (state.presentationOutputHeartbeatTimer !== null) {
    window.clearInterval(state.presentationOutputHeartbeatTimer);
    state.presentationOutputHeartbeatTimer = null;
  }
}

function syncPresentationOutputHeartbeat() {
  const session = state.presentationSession;
  if (session.mode !== "localDualScreen" || !["activating", "active"].includes(session.phase)) {
    stopPresentationOutputHeartbeat();
    return;
  }
  if (state.presentationOutputHeartbeatTimer === null) {
    // A live Host lease is independent of decoder readiness, media events,
    // cache waits and paused playback. Keep the existing publication cadence.
    state.presentationOutputHeartbeatTimer = window.setInterval(
      () => publishPresentationOutputState(), presentationOutputClockIntervalMs,
    );
  }
}

function ensurePresentationOutputChannel() {
  const sync = presentationSyncApi();
  if (!sync) {
    return null;
  }
  if (!state.presentationOutputReadyListener) {
    let previous = null;
    const ready = (candidate) => {
      if (candidate?.type !== "output-ready"
        || candidate.payload?.generation !== state.presentationSession.generation
        || !sync.acceptsEnvelope(previous, candidate)) return;
      previous = candidate;
      // The initial scene can precede the new window's session initialization.
      // Replay after readiness, including when no song/state changes follow.
      publishPresentationOutputState(undefined, { force: true });
    };
    state.presentationOutputReadyListener = ready;
    window.addEventListener("storage", event => {
      if (event.key !== sync.storageKey || !event.newValue) return;
      try { ready(JSON.parse(event.newValue)); } catch { /* Ignore malformed messages. */ }
    });
    if (typeof BroadcastChannel === "function") {
      state.presentationOutputChannel = new BroadcastChannel(sync.channelName);
      state.presentationOutputChannel.addEventListener("message", event => ready(event.data));
    }
  }
  return state.presentationOutputChannel;
}

// Desktop WebViews need not share browser storage, so the shell relays the
// same envelope to the audience window. Keep one request in flight and send
// only the newest envelope; the audience discards older sequences.
function relayPresentationOutputState(envelope) {
  const invoke = tauriInvoke("presentation");
  if (typeof invoke !== "function") {
    return false;
  }
  state.presentationOutputRelayPending = { generation: state.presentationSession.generation, envelope };
  if (state.presentationOutputRelayInFlight) {
    return true;
  }
  const next = state.presentationOutputRelayPending;
  state.presentationOutputRelayPending = null;
  state.presentationOutputRelayInFlight = true;
  invoke("publish_presentation_output_state", next)
    .catch(() => {})
    .finally(() => {
      state.presentationOutputRelayInFlight = false;
      const pending = state.presentationOutputRelayPending;
      if (pending?.generation === state.presentationSession.generation) {
        relayPresentationOutputState(pending.envelope);
      } else {
        state.presentationOutputRelayPending = null;
      }
    });
  return true;
}

function publishPresentationOutputState(session = state.hostPlaybackSession, { force = false } = {}) {
  const sync = presentationSyncApi();
  if (
    !sync
    || state.presentationSession.mode !== "localDualScreen"
    || !["activating", "active"].includes(state.presentationSession.phase)
  ) {
    return false;
  }
  const nativeOutput=state.data?.media_output?.target==='native';
  const video = nativeOutput ? state.nativeOutputPreview?.video() : session?.video || activePrimaryVideoElement();
  const audio = session?.audio;
  const now = Date.now();
  const scene = currentPresentationScene();
  const internetQrImage = String(state.internetRemoteDisplay?.qr_image || "");
  const ownsAudio = !nativeOutput && session?.readyCommitted && audio
    && isCurrentHostPlaybackSession(session, video, audio);
  const outputClock = ownsAudio && !session.seekSettling ? audio.bilikaraAudioClock : null;
  const outputTime = ownsAudio && !session.seekSettling
    ? Number(outputClock ? (outputClock.outputTime?.() ?? outputClock.time()) : audio.currentTime) : NaN;
  // Host video can pause/seek internally to follow captured audio. Forwarding
  // those decoder observations as transport intent makes the audience repeat
  // every hold/correction, even while the actual audio output keeps advancing.
  const outputRate = Number((ownsAudio ? audio : video)?.playbackRate || 1);
  const pitchDelay = Number(audio?.bilikaraPitch?.delay(outputRate) || 0);
  const mediaTime = Number.isFinite(outputTime)
    ? outputTime + currentAvOffsetSeconds() - pitchDelay : Number(video?.currentTime || 0);
  const outputPlaying = ownsAudio && !session.seekSettling
    ? session.logicalPlayIntent && state.localShouldBePlaying && mediaTime >= 0
      && (outputClock ? outputClock.isOutputRunning()
        : !audio.paused && audio.readyState >= 2 && !audio.seeking && !audio.error)
    : video && !video.paused;
  const clock = {
    itemIdentity: scene.currentItemIdentity,
    mediaTime: Math.max(0, mediaTime),
    sampledAt: now,
    paused: nativeOutput ? !state.data.media_output.desired_playing : !outputPlaying,
    playbackRate: Math.max(0.1, Number((ownsAudio ? audio : video)?.playbackRate || 1)),
    seeking: ownsAudio ? Boolean(session.seekSettling) : Boolean(video?.seeking),
  };
  const payload = {
    scene,
    clock,
    language: state.language,
    incomingRequest: state.presentationIncomingRequest || null,
    actionFeedback: state.presentationActionFeedback || null,
    remoteAccess: remoteAccessForPresentation(),
    remoteMenuVisible: Boolean((window.BilikaraNativePresentation || window.BilikaraAndroidPresentation) && state.remoteQrPinned),
    internetRemote: {
      active: Boolean(state.internetRemoteDisplay?.active),
      hint: String(state.internetRemoteDisplay?.hint || "").slice(0, 512),
      connected_count: Math.max(0, Math.trunc(Number(state.internetRemoteDisplay?.connected_count) || 0)),
      password: String(state.internetRemoteDisplay?.password || "").slice(0, 32),
      qr_image: (internetQrImage.startsWith("data:image/png;base64,")
        || internetQrImage.startsWith("data:image/svg+xml;base64,"))
        ? internetQrImage.slice(0, 524_288)
        : "",
    },
  };
  // Only the media clock needs periodic transport. Metadata and explicit
  // playback changes must bypass that cadence, including an unchanged replay
  // requested by a newly opened audience window.
  const signature = JSON.stringify({
    ...payload,
    // QR data images are immutable strings; compare them directly below rather
    // than encoding up to 512 KiB on every suppressed clock observation. Keep
    // the complete payload on every actual send and on forced output replay.
    remoteAccess: { ...payload.remoteAccess, qr_image: undefined },
    internetRemote: { ...payload.internetRemote, qr_image: undefined },
    clock: { ...clock, mediaTime: undefined, sampledAt: undefined },
  });
  const previous = state.presentationOutputLastPublication;
  const clockJumped = previous && Math.abs(
    sync.predictedMediaTime(previous.clock, now) - clock.mediaTime,
  ) > sync.softSyncThresholdSeconds;
  const interval = clock.paused ? presentationOutputHeartbeatMs : presentationOutputClockIntervalMs;
  if (!force && previous?.signature === signature
    && previous.remoteQrImage === payload.remoteAccess.qr_image
    && previous.internetQrImage === payload.internetRemote.qr_image && !clockJumped
    && now - previous.sentAt < interval) return false;
  state.presentationOutputLastPublication = { signature, clock, sentAt: now,
    remoteQrImage: payload.remoteAccess.qr_image, internetQrImage: payload.internetRemote.qr_image };
  const envelope = sync.makeEnvelope("master-state", payload, {
    senderId: state.presentationOutputSenderId,
    sequence: ++state.presentationOutputSequence,
    sentAt: now,
  });
  if ((window.BilikaraNativePresentation || window.BilikaraAndroidPresentation)) {
    (window.BilikaraNativePresentation || window.BilikaraAndroidPresentation).postMaster(envelope);
    return true;
  }
  // Native WebViews have an explicit relay. Repeating the same large scene
  // through browser storage synchronously blocks both windows for no benefit.
  if (relayPresentationOutputState(envelope)) return true;
  ensurePresentationOutputChannel()?.postMessage(envelope);
  if(nativeOutput)return true; // The private live URI never enters browser storage.
  try {
    localStorage.setItem(sync.storageKey, JSON.stringify(envelope));
    localStorage.removeItem(sync.storageKey);
  } catch {
    // BroadcastChannel is primary; storage is only a same-origin fallback.
  }
  return true;
}

const presentationModes = new Set(["singleScreen", "localDualScreen", "networkRenderer"]);
const presentationPhases = new Set(["inactive", "activating", "active", "recovering"]);

function normalizePresentationSession(candidate) {
  if (!candidate || typeof candidate !== "object") {
    return null;
  }
  const mode = String(candidate.mode || "");
  const phase = String(candidate.phase || "");
  const generation = Number(candidate.generation);
  const lastAcceptedCommandSequence = Number(candidate.lastAcceptedCommandSequence || 0);
  const lastAppliedCommandSequence = Number(candidate.lastAppliedCommandSequence || 0);
  if (
    !presentationModes.has(mode)
    || !presentationPhases.has(phase)
    || !Number.isSafeInteger(generation)
    || generation < 0
    || !Number.isSafeInteger(lastAcceptedCommandSequence)
    || lastAcceptedCommandSequence < 0
    || !Number.isSafeInteger(lastAppliedCommandSequence)
    || lastAppliedCommandSequence < 0
    || lastAppliedCommandSequence > lastAcceptedCommandSequence
    || candidate.playbackAuthority !== "host"
    || (mode === "networkRenderer"
      ? candidate.mediaRendererOwner !== "networkRenderer"
      : candidate.mediaRendererOwner !== "host")
  ) {
    return null;
  }
  return {
    mode,
    phase,
    generation,
    selectedOutputDisplayId: String(candidate.selectedOutputDisplayId || ""),
    controllerDisplayId: String(candidate.controllerDisplayId || ""),
    hostReady: Boolean(candidate.hostReady),
    controllerReady: Boolean(candidate.controllerReady),
    lastAcceptedCommandSequence,
    lastAppliedCommandSequence,
    playbackAuthority: "host",
    mediaRendererOwner: candidate.mediaRendererOwner,
    recoveryReason: String(candidate.recoveryReason || ""),
  };
}

function presentationPhaseRank(session) {
  if (session.phase === "inactive") return 4;
  if (session.phase === "recovering") return 3;
  if (session.phase === "active") return 2;
  if (session.phase === "activating") return 1;
  return 0;
}

function presentationCompositionActive(session = state.presentationSession) {
  return state.presentationAppliedComposition === "stageOnly"
    && session.mode === "localDualScreen"
    && (session.phase === "activating" || session.phase === "active");
}

// Every native engine can paint into the dual-screen Audience window: its one
// decoder keeps running and only the picture moves between windows.
const NATIVE_AUDIENCE_ENGINES = ["gstreamer", "windows", "macos", "android", "ios"];

function nativeAudienceSurfaceActive(session = state.hostPlaybackSession) {
  return Boolean(session?.native) && NATIVE_AUDIENCE_ENGINES.includes(session.engine)
    && presentationCompositionActive();
}

function clearPresentationCursorTimer() {
  if (state.presentationCursorHideTimer) {
    window.clearTimeout(state.presentationCursorHideTimer);
    state.presentationCursorHideTimer = null;
  }
}

function revealPresentationCursor() {
  document.body?.classList.remove("is-presentation-cursor-hidden");
  clearPresentationCursorTimer();
}

function handlePresentationPointerMove() {
  revealPresentationCursor();
}

function applyPresentationCompositionDom(generation, composition) {
  if (
    !Number.isSafeInteger(generation)
    || generation !== state.presentationSession.generation
    || !["combined", "stageOnly"].includes(composition)
  ) {
    return false;
  }
  const active = composition === "stageOnly"
    && state.presentationSession.mode === "localDualScreen"
    && ["activating", "active"].includes(state.presentationSession.phase);
  state.presentationAppliedComposition = active ? "stageOnly" : "combined";
  const local = state.hostPlaybackSession;
  if (["android", "ios", "macos", "windows"].includes(local?.engine) && selectedMediaEngine() === "legacy") {
    remountCurrentHostPlaybackSession(local, { reason: "presentation" });
  }
  state.playerFullscreenInteraction?.sync();
  state.presentationCompositionGeneration = generation;
  document.body?.classList.toggle("is-presentation-control-host", active || ["purek","native"].includes(state.data?.media_output?.target));
  document.body?.classList.remove("is-presentation-stage-only");
  if (elements.playerFrame) {
    elements.playerFrame.inert = active;
  }
  if (active) {
    hideMountedPlayerControls();
  } else {
    clearPresentationCursorTimer();
    document.body?.classList.remove("is-presentation-cursor-hidden");
  }
  renderCurrentPresentationScene();
  if (typeof renderPresentationHostSurface === "function") {
    renderPresentationHostSurface();
  }
  renderPlayerFullscreenButton();
  if (typeof syncNarrowToolLayout === "function") {
    syncNarrowToolLayout();
  }
  if (typeof schedulePersistentStageMeasurement === "function") {
    schedulePersistentStageMeasurement();
  }
  return true;
}

function presentationAnimationFrame() {
  if (typeof window.requestAnimationFrame !== "function") {
    return Promise.resolve();
  }
  return new Promise((resolve) => window.requestAnimationFrame(() => resolve()));
}

async function applyPresentationComposition(candidate) {
  const generation = Number(candidate?.generation);
  const composition = String(candidate?.composition || "");
  if (!applyPresentationCompositionDom(generation, composition)) {
    return false;
  }
  const session = state.presentationSession;
  const shouldAcknowledge = (
    composition === "stageOnly"
    && session.phase === "activating"
    && !session.hostReady
  ) || (
    composition === "combined"
    && session.phase === "recovering"
    && !session.hostReady
  );
  const readyKey = `${generation}:${composition}`;
  if (!shouldAcknowledge || state.presentationHostReadyKey === readyKey) {
    return true;
  }
  state.presentationHostReadyKey = readyKey;
  await presentationAnimationFrame();
  const invoke = tauriInvoke("presentation");
  if (typeof invoke !== "function") {
    return false;
  }
  try {
    await handlePresentationSession(await invoke("mark_presentation_host_ready", {
      generation,
      composition,
    }));
  } catch (error) {
    state.presentationHostReadyKey = "";
    setAppMessage(t("display.presentationReadyFailed", {
      message: error?.message || String(error),
    }), true, "display.presentationReadyFailed");
    return false;
  }
  return true;
}

function applyPresentationSession(candidate) {
  const session = normalizePresentationSession(candidate);
  if (!session) {
    return null;
  }
  const current = state.presentationSession;
  if (
    session.generation < current.generation
    || (
      session.generation === current.generation
      && presentationPhaseRank(session) < presentationPhaseRank(current)
    )
  ) {
    return null;
  }
  if (session.generation !== current.generation) {
    state.presentationLastAppliedCommandSequence = 0;
    state.presentationPlaybackRevision = 0;
    state.presentationPlaybackPublishSignature = "";
    state.presentationHostReadyKey = "";
  }
  state.presentationSession = session;
  state.performanceRecording?.controlsChanged();
  syncPresentationOutputHeartbeat();
  state.presentationLastAppliedCommandSequence = Math.max(
    state.presentationLastAppliedCommandSequence,
    session.lastAppliedCommandSequence,
  );
  if (session.selectedOutputDisplayId) {
    state.presentationSelectedDisplayId = session.selectedOutputDisplayId;
  }
  renderPresentationOutputControl();
  return session;
}

function normalizePresentationDisplayInfo(candidate) {
  if (!candidate || typeof candidate !== "object" || !Array.isArray(candidate.displays)) {
    return null;
  }
  const displays = candidate.displays.flatMap((display) => {
    if (!display || typeof display !== "object") {
      return [];
    }
    const id = String(display.id || "").trim();
    if (!id || id.length > 1024) {
      return [];
    }
    return [{
      id,
      name: String(display.name || ""),
      positionX: Number(display.positionX || 0),
      positionY: Number(display.positionY || 0),
      width: Math.max(0, Number(display.width || 0)),
      height: Math.max(0, Number(display.height || 0)),
      scaleFactor: Math.max(0, Number(display.scaleFactor || 0)),
      builtIn: Boolean(display.builtIn),
      controller: Boolean(display.controller),
      primary: Boolean(display.primary),
      selectable: Boolean(display.selectable),
      mirrored: Boolean(display.mirrored),
      identityStable: Boolean(display.identityStable),
      identityQuality: ["stable", "pending"].includes(display.identityQuality) ? display.identityQuality : "unstable",
      ...(display.requiresConnection === true ? {requiresConnection: true} : {}),
      ...(display.identifiable === false ? {identifiable: false} : {}),
      ...(display.identificationRequiresConnection === true ? {identificationRequiresConnection:true} : {}),
      ...(typeof display.replacesDisplayId === "string" ? {replacesDisplayId: display.replacesDisplayId} : {}),
    }];
  });
  return {
    monitorCount: Math.max(displays.length, Number(candidate.monitorCount || 0)),
    displays,
    controllerDisplayId: String(candidate.controllerDisplayId || ""),
    recommendedDisplayId: String(candidate.recommendedDisplayId || ""),
    ...(candidate.preferRecommendedOnDisconnect === true ? {preferRecommendedOnDisconnect: true} : {}),
    ...(candidate.discoveryStatus === undefined ? {} : {discoveryStatus: candidate.discoveryStatus}),
  };
}

function preservePresentationDisplayOrder(previousDisplays, nextDisplays) {
  const nextById = new Map(nextDisplays.map((display) => [display.id, display]));
  const ordered = [];
  const retainedIds = new Set();
  for (const previous of previousDisplays || []) {
    const current = nextById.get(previous.id);
    if (!current) {
      continue;
    }
    ordered.push(current);
    retainedIds.add(current.id);
  }
  for (const display of nextDisplays) {
    if (!retainedIds.has(display.id)) {
      ordered.push(display);
    }
  }
  return ordered;
}

function applyPresentationDisplayInfo(candidate) {
  const info = normalizePresentationDisplayInfo(candidate);
  if (!info) {
    return null;
  }
  info.displays = preservePresentationDisplayOrder(
    state.presentationDisplayInfo?.displays || [],
    info.displays,
  );
  state.presentationDisplayInfo = info;
  state.presentationDisplayError = "";
  if (state.presentationSession.phase === "inactive" && !state.presentationSelectionInitialized) {
    if (info.displays.some(
      (display) => display.id === info.recommendedDisplayId && display.selectable,
    )) {
      state.presentationSelectionInitialized = true;
      state.presentationSelectedDisplayId = info.recommendedDisplayId;
    }
  }
  if (
    state.presentationSession.phase === "inactive"
    && state.presentationSelectedDisplayId
    && !info.displays.some(
      (display) => display.id === state.presentationSelectedDisplayId && display.selectable,
    )
  ) {
    state.presentationSelectedDisplayId = info.displays.find(display => display.selectable
      && display.replacesDisplayId === state.presentationSelectedDisplayId)?.id
      || (info.preferRecommendedOnDisconnect ? info.recommendedDisplayId : "");
  }
  const selected = info.displays.find(
    (display) => display.id === state.presentationSelectedDisplayId,
  );
  if (!selected?.controller) {
    state.presentationSelectedHostDisplayId = "";
  } else {
    const alternatives = info.displays.filter((display) => (
      display.id !== selected.id && display.identityStable && !display.mirrored
    ));
    const selectedHostIsAvailable = alternatives.some(
      (display) => display.id === state.presentationSelectedHostDisplayId,
    );
    if (!selectedHostIsAvailable) {
      state.presentationSelectedHostDisplayId = alternatives.find(
        (display) => display.builtIn,
      )?.id || "";
    }
  }
  renderPresentationOutputControl();
  return info;
}

async function refreshPresentationDisplays({ announceError = false } = {}) {
  const invoke = tauriInvoke("presentation");
  if (state.presentationDisplayRefreshTimer !== null) {
    window.clearTimeout(state.presentationDisplayRefreshTimer);
    state.presentationDisplayRefreshTimer = null;
  }
  if (typeof invoke !== "function" || state.presentationDisplayBusy) {
    return null;
  }
  state.presentationDisplayBusy = true;
  renderPresentationOutputControl();
  try {
    return applyPresentationDisplayInfo(await invoke("get_presentation_displays"));
  } catch (error) {
    state.presentationDisplayError = error?.message || String(error);
    if (announceError) {
      setAppMessage(t("display.presentationDiscoveryFailed", {
        message: state.presentationDisplayError,
      }), true, "display.presentationDiscoveryFailed");
    }
    return null;
  } finally {
    state.presentationDisplayBusy = false;
    renderPresentationOutputControl();
    if (state.presentationDisplayRefreshPending) {
      state.presentationDisplayRefreshPending = false;
      schedulePresentationDisplayRefreshFromWindowEvent();
    }
  }
}

async function showPresentationDisplayIdentifiers({ announceError = false } = {}) {
  const invoke = tauriInvoke("presentation");
  const displayIds = (state.presentationDisplayInfo?.displays || [])
    .filter(display => display && (display.identifiable !== false || display.identificationRequiresConnection === true))
    .map((display) => display.id)
    .filter(Boolean);
  if (
    typeof invoke !== "function"
    || state.presentationIdentifiersBusy
    || state.presentationDisplayBusy
    || state.presentationControlBusy
    || state.presentationSession.phase !== "inactive"
    || !displayIds.length
  ) {
    return false;
  }
  state.presentationIdentifiersBusy = true;
  renderPresentationOutputControl();
  try {
    await invoke("show_presentation_display_identifiers", {
      displayIds,
      theme: normalizeTheme(state.theme),
      language: normalizeLanguage(state.language),
      ...(globalThis.document?.documentElement?.dataset?.hostPlatform === "ios" ? presentationIdentifierAppearance(displayIds) : {}),
    });
    return true;
  } catch (error) {
    if (announceError) {
      setAppMessage(t("display.identificationFailed", {
        message: error?.message || String(error),
      }), true, "display.identificationFailed");
    }
    return false;
  } finally {
    state.presentationIdentifiersBusy = false;
    renderPresentationOutputControl();
  }
}

function presentationIdentifierAppearance(displayIds) {
  // Resolve the real shared theme tokens once, on explicit Identify. Send only
  // five bounded sRGB tuples; native code accepts no arbitrary CSS or HTML.
  const probe=document.createElement("span"),canvas=document.createElement("canvas");
  canvas.width=canvas.height=1;
  probe.style.cssText="position:fixed;visibility:hidden;pointer-events:none;width:1px;height:1px";
  document.body.append(probe);
  try {
    const context=canvas.getContext("2d");
    if(!context)throw new Error("display_unavailable");
    const read=(property,value)=>{
      probe.style.setProperty(property,value);
      const style=getComputedStyle(probe),color=property==="border"?style.borderTopColor:style.getPropertyValue(property);
      context.clearRect(0,0,1,1);context.fillStyle=color;context.fillRect(0,0,1,1);
      return Array.from(context.getImageData(0,0,1,1).data);
    };
    return {displayNumbers:Object.fromEntries(displayIds.map(id=>[id,presentationDisplayNumber(id)])),
      colors:{fill:read("background-color","var(--settings-panel-bg)"),ink:read("color","var(--ink)"),muted:read("color","var(--muted)"),accent:read("color","var(--accent)"),outline:read("border","var(--settings-panel-border)")},
      reduceMotion:Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches)};
  }finally{probe.remove();}
}

function dismissPresentationDisplayIdentifiers() {
  const invoke = tauriInvoke("presentation");
  if (typeof invoke !== "function") {
    return;
  }
  invoke("dismiss_presentation_display_identifiers").catch(() => {});
}

const presentationDisplayRefreshDebounceMs = 280;

function schedulePresentationDisplayRefreshFromWindowEvent() {
  state.performanceRecording?.geometryChanged();
  if (
    !state.presentationSettingsOpen
    || state.presentationSession.phase !== "inactive"
  ) {
    return;
  }
  if (state.presentationDisplayRefreshTimer !== null) {
    window.clearTimeout(state.presentationDisplayRefreshTimer);
  }
  state.presentationDisplayRefreshTimer = window.setTimeout(() => {
    state.presentationDisplayRefreshTimer = null;
    if (
      !state.presentationSettingsOpen
      || state.presentationSession.phase !== "inactive"
    ) {
      return;
    }
    if (state.presentationDisplayBusy) {
      state.presentationDisplayRefreshPending = true;
      return;
    }
    refreshPresentationDisplays().catch(() => {});
  }, presentationDisplayRefreshDebounceMs);
}

function presentationDisplayById(displayId) {
  const displays = state.presentationDisplayInfo?.displays;
  return (Array.isArray(displays) ? displays : []).find(
    (display) => display?.id === displayId,
  ) || null;
}

function presentationDisplayNumber(displayId) {
  const displays = state.presentationDisplayInfo?.displays;
  const index = (Array.isArray(displays) ? displays : []).findIndex(
    (display) => display?.id === displayId,
  );
  return index >= 0 ? index + 1 : 0;
}

function presentationHostAlternatives(target = presentationDisplayById(
  state.presentationSelectedDisplayId,
)) {
  if (!target?.controller) {
    return [];
  }
  return (state.presentationDisplayInfo?.displays || []).filter((display) => (
    display.id !== target.id && display.identityStable && !display.mirrored
  ));
}

function resolvedPresentationHostDisplayId(target = presentationDisplayById(
  state.presentationSelectedDisplayId,
)) {
  if (!target?.controller) {
    return "";
  }
  const alternatives = presentationHostAlternatives(target);
  if (alternatives.some(
    (display) => display.id === state.presentationSelectedHostDisplayId,
  )) {
    return state.presentationSelectedHostDisplayId;
  }
  const builtIn = alternatives.find((display) => display.builtIn);
  if (builtIn) {
    return builtIn.id;
  }
  return "";
}

const presentationDeviceIconShapes = Object.freeze({
  host: [
    ["rect", { x: "2.5", y: "3.5", width: "19", height: "14", rx: "2" }],
    ["path", { d: "M8 21h8M12 17.5V21M6.5 8h11M6.5 12.5h11" }],
    ["circle", { cx: "10", cy: "8", r: "1.15", fill: "currentColor", stroke: "none" }],
    ["circle", { cx: "15", cy: "12.5", r: "1.15", fill: "currentColor", stroke: "none" }],
  ],
  output: [
    ["rect", { x: "2.5", y: "3.5", width: "19", height: "14", rx: "2" }],
    ["path", { d: "M8 21h8M12 17.5V21" }],
    ["path", { d: "m10 7.5 5 3-5 3z", fill: "currentColor", stroke: "none" }],
  ],
});

function createPresentationDeviceIcon(iconType) {
  const iconElement = document.createElement("span");
  iconElement.className = "presentation-device-icon";
  iconElement.setAttribute("aria-hidden", "true");
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.8");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  const shapes = presentationDeviceIconShapes[iconType] || presentationDeviceIconShapes.output;
  for (const [tagName, attributes] of shapes) {
    const shape = document.createElementNS("http://www.w3.org/2000/svg", tagName);
    for (const [name, value] of Object.entries(attributes)) {
      shape.setAttribute(name, value);
    }
    svg.append(shape);
  }
  iconElement.append(svg);
  return iconElement;
}

function createPresentationDisplayOption(
  display,
  iconType = display.controller ? "host" : "output",
) {
  const selected = display.id === state.presentationSelectedDisplayId;
  const sessionActive = state.presentationSession.phase !== "inactive";
  const active = display.id === state.presentationSession.selectedOutputDisplayId
    && state.presentationSession.phase === "active";
  const button = document.createElement("button");
  button.type = "button";
  button.className = `presentation-display-option${selected ? " is-selected" : ""}`;
  button.dataset.presentationDisplayId = display.id;
  button.disabled = state.presentationControlBusy
    || state.presentationDisplayBusy
    || sessionActive
    || !display.selectable;
  button.setAttribute("aria-pressed", String(selected));

  const number = document.createElement("span");
  number.className = "presentation-display-index";
  const displayNumber = presentationDisplayNumber(display.id);
  number.textContent = displayNumber > 0 ? String(displayNumber) : "";
  number.setAttribute("aria-hidden", "true");

  const copy = document.createElement("span");
  copy.className = "presentation-display-copy";
  const name = document.createElement("span");
  name.className = "presentation-display-name";
  name.textContent = display.name || t("display.unnamedDisplay", { number: 1 });
  const detail = document.createElement("span");
  detail.className = "presentation-display-detail";
  const resolution = display.width && display.height
    ? `${display.width} × ${display.height}`
    : t("display.resolutionUnknown");
  const builtInSuffix = display.builtIn ? ` · ${t("display.builtInDisplay")}` : "";
  detail.textContent = display.requiresConnection
    ? t("display.connectForScreenInfo")
    : display.mirrored
    ? `${resolution} · ${t("display.presentationMirrored")}`
    : display.identityStable && display.identityQuality === "stable"
      ? `${resolution}${builtInSuffix}`
      : `${resolution} · ${t("display.presentationIdentityUnavailable")}`;
  copy.append(name, detail);
  const status = document.createElement("span");
  status.className = "presentation-display-state";
  status.textContent = active
    ? t("display.displaying")
    : selected
      ? t("display.selected")
      : display.controller
        ? t("display.controllerDisplay")
        : "";
  button.append(
    number,
    createPresentationDeviceIcon(iconType),
    copy,
    status,
  );
  return button;
}

function createPresentationHostDisplayOption(display) {
  const selected = display.id === state.presentationSelectedHostDisplayId;
  const button = createPresentationDisplayOption({
    ...display,
    controller: false,
    selectable: true,
  }, "host");
  button.classList.toggle("is-selected", selected);
  button.dataset.presentationDisplayId = "";
  button.dataset.presentationHostDisplayId = display.id;
  button.setAttribute("aria-pressed", String(selected));
  const status = button.querySelector(".presentation-display-state");
  if (status) {
    status.textContent = selected ? t("display.hostDestination") : "";
  }
  return button;
}

function presentationDiscoveryStatus() {
  if (typeof tauriInvoke("presentation") !== "function") return "unsupported";
  if (state.presentationDisplayBusy) return "discovering";
  if (state.presentationDisplayError) return "failed";
  const info = state.presentationDisplayInfo;
  if (!info) return "discovering";
  if (!Array.isArray(info.displays) || info.displays.some(display => !display || typeof display !== "object")) return "failed";
  const selectable = info.displays.some(display => display.selectable);
  if (info.discoveryStatus) {
    if (!["available", "no_targets", "mirroring_only", "unsupported"].includes(info.discoveryStatus)) return "failed";
    if ((info.discoveryStatus === "available") !== selectable) return "failed";
    return info.discoveryStatus;
  }
  return selectable ? "available"
    : info.displays.some(display => display.mirrored === true) ? "mirroring_only" : "no_targets";
}

function renderPresentationDisplayList() {
  const list = elements.presentationDisplayList;
  if (!list) {
    return;
  }
  const displays = Array.isArray(state.presentationDisplayInfo?.displays)
    ? state.presentationDisplayInfo.displays.filter(display => display && typeof display === "object") : [];
  const discovery = presentationDiscoveryStatus();
  list.dataset.discoveryStatus = discovery;
  const fragment = document.createDocumentFragment();
  for (const display of displays) {
    fragment.append(createPresentationDisplayOption(display));
  }
  if (discovery !== "available") {
    const empty = document.createElement("p");
    empty.className = "presentation-display-empty";
    empty.setAttribute("role", "status");
    empty.textContent = t(`display.discovery.${discovery}`);
    fragment.append(empty);
  }
  if (state.presentationDisplayBusy) {
    list.setAttribute("aria-busy", "true");
  } else {
    list.removeAttribute("aria-busy");
  }
  list.replaceChildren(fragment);

  const target = presentationDisplayById(state.presentationSelectedDisplayId);
  const alternatives = presentationHostAlternatives(target);
  const hostDisplayId = resolvedPresentationHostDisplayId(target);
  const hostDestination = alternatives.find((display) => display.id === hostDisplayId);
  const showHostTarget = Boolean(target?.controller && alternatives.length);
  elements.presentationHostTargetSection?.classList.toggle("hidden", !showHostTarget);
  if (elements.presentationHostTargetSummary) {
    elements.presentationHostTargetSummary.textContent = hostDestination
      ? t("display.hostWillMoveTo", {
        number: presentationDisplayNumber(hostDestination.id),
        monitor: hostDestination.name || t("display.unnamedDisplay", {
          number: presentationDisplayNumber(hostDestination.id),
        }),
        default: hostDestination.builtIn ? t("display.defaultSuffix") : "",
      })
      : t("display.presentationSelectHostDisplay");
  }
  if (elements.presentationHostDisplayList) {
    const hostFragment = document.createDocumentFragment();
    if (showHostTarget) {
      alternatives.forEach((display) => {
        hostFragment.append(createPresentationHostDisplayOption(display));
      });
    }
    elements.presentationHostDisplayList.replaceChildren(hostFragment);
  }
}

function renderPresentationOutputControl() {
  const settings = elements.presentationSettings;
  const button = elements.presentationOutputButton;
  const status = elements.presentationOutputStatus;
  if (!settings || !button || !status) {
    return;
  }
  const nativeAvailable = typeof tauriInvoke("presentation") === "function";
  const discovery = presentationDiscoveryStatus();
  settings.classList.toggle("hidden", false);
  if (!nativeAvailable) {
    button.disabled = true;
    button.removeAttribute("aria-busy");
    setElementAttribute(button, "aria-label", t("display.discovery.unsupported"));
    setTextContent(status, t("display.discovery.unsupported"));
    setTextContent(elements.presentationOutputSummary, t("display.outputOff"));
    setTextContent(elements.presentationOutputMeta, t("display.discovery.unsupported"));
    if (elements.presentationRefreshButton) elements.presentationRefreshButton.disabled = true;
    if (elements.presentationIdentifyButton) {
      elements.presentationIdentifyButton.disabled = true;
      elements.presentationIdentifyButton.removeAttribute("aria-busy");
    }
    renderPresentationDisplayList();
    return;
  }
  // The network lease does not turn on the physical display switch.
  const networkRenderer = state.presentationSession.mode === "networkRenderer";
  const session = networkRenderer ? { ...state.presentationSession, phase: "inactive" } : state.presentationSession;
  const selectedId = session.selectedOutputDisplayId || state.presentationSelectedDisplayId;
  const selected = presentationDisplayById(selectedId);
  const hostDisplayId = typeof resolvedPresentationHostDisplayId === "function"
    ? resolvedPresentationHostDisplayId(selected)
    : "";
  const requiresHostConfirmation = Boolean(selected?.controller && !hostDisplayId);
  const monitorName = selected?.name || t("display.secondaryDisplay");
  const hasSelectableDisplay = discovery === "available";
  const noExternalDisplayAvailable = (
    session.phase === "inactive"
      && !state.presentationDisplayBusy
      && !state.presentationDisplayError
      && Boolean(state.presentationDisplayInfo)
      && !hasSelectableDisplay
  );
  const statusText = session.phase === "inactive" && ["unsupported", "mirroring_only"].includes(discovery)
    ? t(`display.discovery.${discovery}`)
    : state.presentationControlBusy
    ? t("display.presentationTransitioning")
    : session.phase === "active"
      ? t("display.presentationActive", { monitor: monitorName })
      : session.phase === "activating"
        ? t("display.presentationActivating", { monitor: monitorName })
        : session.phase === "recovering"
          ? t("display.presentationRecovering")
          : noExternalDisplayAvailable
            ? t("display.presentationNoExternalDisplay")
            : state.presentationSelectedDisplayId
              ? requiresHostConfirmation
                ? t("display.presentationSelectHostDisplay")
                : t("display.presentationTargetSelected", { monitor: monitorName })
              : t("display.presentationSelectDisplay");
  const summaryText = state.presentationControlBusy
    ? t("display.presentationTransitioning")
    : session.phase === "active"
      ? t("display.dualOutputOn")
      : session.phase === "inactive"
        ? t("display.outputOff")
        : t("display.presentationTransitioning");
  const metaText = ["unsupported", "mirroring_only", "failed"].includes(discovery)
    ? t(`display.discovery.${discovery}`)
    : state.presentationDisplayBusy
    ? t("display.detectingDisplays")
    : state.presentationDisplayError
      ? t("display.presentationUnavailable")
      : state.presentationDisplayInfo
        ? t("display.displayCount", { count: state.presentationDisplayInfo.monitorCount })
        : t("display.detectingDisplays");
  const canActivate = session.phase === "inactive"
    && discovery === "available"
    && Boolean(selected?.selectable)
    && !requiresHostConfirmation;
  const canDeactivate = session.phase === "active" || session.phase === "activating";
  const disabled = networkRenderer || state.data?.media_output?.target === "purek" || state.presentationControlBusy
    || state.presentationDisplayBusy
    || !(canActivate || canDeactivate);
  const signature = JSON.stringify({
    session,
    selectedId: state.presentationSelectedDisplayId,
    selectedHostId: state.presentationSelectedHostDisplayId,
    displayInfo: state.presentationDisplayInfo,
    displayError: state.presentationDisplayError,
    displayBusy: state.presentationDisplayBusy,
    controlBusy: state.presentationControlBusy,
    networkOutput:networkOutputOwnsPlayback(),
    identifiersBusy: state.presentationIdentifiersBusy,
    language: state.language,
  });
  if (signature === state.presentationOutputRenderSignature) {
    return;
  }
  state.presentationOutputRenderSignature = signature;
  setTextContent(status, statusText);
  setTextContent(elements.presentationOutputSummary, summaryText);
  setTextContent(elements.presentationOutputMeta, metaText);
  button.disabled = disabled;
  setElementAttribute(button, "aria-checked", String(session.phase !== "inactive"));
  setElementAttribute(
    button,
    "aria-label",
    canDeactivate ? t("display.stopPresentation") : t("display.startPresentation"),
  );
  if (state.presentationControlBusy) {
    setElementAttribute(button, "aria-busy", "true");
  } else {
    button.removeAttribute("aria-busy");
  }
  setClassToggle(settings, "is-active", session.phase === "active");
  setClassToggle(elements.presentationStateDot, "is-active", session.phase === "active");
  setClassToggle(
    elements.presentationStateDot,
    "is-connecting",
    session.phase === "activating" || session.phase === "recovering",
  );
  setClassToggle(elements.presentationRefreshButton, "is-loading", state.presentationDisplayBusy);
  if (elements.presentationRefreshButton) {
    elements.presentationRefreshButton.disabled = discovery === "unsupported" || state.presentationDisplayBusy
      || state.presentationControlBusy
      || session.phase !== "inactive";
    if (state.presentationDisplayBusy) {
      elements.presentationRefreshButton.setAttribute("aria-busy", "true");
    } else {
      elements.presentationRefreshButton.removeAttribute("aria-busy");
    }
  }
  if (elements.presentationIdentifyButton) {
    elements.presentationIdentifyButton.disabled = state.presentationIdentifiersBusy
      || state.presentationDisplayBusy
      || state.presentationControlBusy
      || session.phase !== "inactive"
      || !(Array.isArray(state.presentationDisplayInfo?.displays)
        && state.presentationDisplayInfo.displays.some(display => display && (display.identifiable !== false || display.identificationRequiresConnection === true)));
    if (state.presentationIdentifiersBusy) {
      elements.presentationIdentifyButton.setAttribute("aria-busy", "true");
    } else {
      elements.presentationIdentifyButton.removeAttribute("aria-busy");
    }
  }
  renderPresentationDisplayList();
}

async function handlePresentationSession(candidate) {
  const session = applyPresentationSession(candidate);
  if (!session) {
    return null;
  }
  await applyPresentationComposition({
    generation: session.generation,
    composition: session.mode === "localDualScreen" && ["activating", "active"].includes(session.phase)
      ? "stageOnly"
      : "combined",
  });
  if (session.phase === "active") {
    publishPresentationPlaybackState().catch(() => {});
  } else if (
    session.phase === "inactive"
    && session.recoveryReason === "displayDisconnected"
  ) {
    state.presentationSelectedDisplayId = "";
    setAppMessage(t("display.presentationDisconnected"), true);
    await refreshPresentationDisplays();
  } else if ((window.BilikaraNativePresentation || window.BilikaraAndroidPresentation) && session.phase === "inactive"
    && session.recoveryReason.startsWith("output")) {
    setAppMessage(t("display.presentationTransitionFailed", {message:session.recoveryReason}), true, "display.presentationTransitionFailed");
  }
  window.BilikaraPureK?.syncPresentation();
  return session;
}

async function activateLocalPresentation() {
  if(state.data?.media_output?.target === "purek" || state.presentationSession.mode === "networkRenderer")throw new Error(t("mediaOutput.chooseLocal"));
  const invoke = tauriInvoke("presentation");
  const displayId = state.presentationSelectedDisplayId;
  const selected = presentationDisplayById(displayId);
  if (typeof invoke !== "function" || !selected?.selectable) {
    throw new Error(t("display.presentationSelectDisplay"));
  }
  const hostDisplayId = typeof resolvedPresentationHostDisplayId === "function"
    ? (resolvedPresentationHostDisplayId(selected) || null)
    : null;
  await handlePresentationSession(await invoke("activate_local_presentation", {
    displayId,
    hostDisplayId,
  }));
}

async function deactivateLocalPresentation() {
  const invoke = tauriInvoke("presentation");
  if (typeof invoke !== "function") {
    throw new Error(t("display.presentationUnavailable"));
  }
  await handlePresentationSession(await invoke("deactivate_local_presentation", {
    generation: state.presentationSession.generation,
  }));
}

async function toggleLocalPresentation() {
  if (state.presentationControlBusy || state.presentationDisplayBusy || state.presentationSession.mode === "networkRenderer") {
    return;
  }
  state.presentationControlBusy = true;
  renderPresentationOutputControl();
  try {
    if (state.presentationSession.phase === "inactive") {
      await activateLocalPresentation();
    } else {
      await deactivateLocalPresentation();
    }
  } catch (error) {
    setAppMessage(t("display.presentationTransitionFailed", {
      message: error?.message || String(error),
    }), true, "display.presentationTransitionFailed");
  } finally {
    state.presentationControlBusy = false;
    renderPresentationOutputControl();
  }
}

function selectPresentationDisplay(displayId) {
  if (
    state.presentationControlBusy
    || state.presentationDisplayBusy
    || state.presentationSession.phase !== "inactive"
  ) {
    return;
  }
  const target = presentationDisplayById(String(displayId || ""));
  if (!target?.selectable) {
    return;
  }
  state.presentationSelectedDisplayId = target.id;
  const alternatives = presentationHostAlternatives(target);
  state.presentationSelectedHostDisplayId = alternatives.find((display) => display.builtIn)?.id || "";
  renderPresentationOutputControl();
  const replacement = Array.from(
    elements.presentationDisplayList?.querySelectorAll("[data-presentation-display-id]") || [],
  ).find((option) => option.dataset.presentationDisplayId === target.id);
  replacement?.focus();
}

function selectPresentationHostDisplay(displayId) {
  if (
    state.presentationControlBusy
    || state.presentationDisplayBusy
    || state.presentationSession.phase !== "inactive"
  ) {
    return;
  }
  const target = presentationDisplayById(state.presentationSelectedDisplayId);
  const replacement = presentationHostAlternatives(target).find(
    (display) => display.id === String(displayId || ""),
  );
  if (!replacement) {
    return;
  }
  state.presentationSelectedHostDisplayId = replacement.id;
  renderPresentationOutputControl();
  Array.from(
    elements.presentationHostDisplayList?.querySelectorAll("[data-presentation-host-display-id]") || [],
  ).find((option) => option.dataset.presentationHostDisplayId === replacement.id)
    ?.focus();
}

function normalizeControllerCommandEnvelope(candidate) {
  if (!candidate || typeof candidate !== "object" || candidate.target !== "host") {
    return null;
  }
  const generation = Number(candidate.generation);
  const sequence = Number(candidate.sequence);
  const command = candidate.command;
  if (
    !Number.isSafeInteger(generation)
    || generation < 0
    || !Number.isSafeInteger(sequence)
    || sequence < 1
    || !command
    || typeof command !== "object"
  ) {
    return null;
  }
  return { generation, sequence, command };
}

function validControllerSeekTarget(value) {
  return Number.isFinite(value) && value >= 0 && value <= 7 * 24 * 60 * 60;
}

function seekHostPlayer(video, audio, targetTime) {
  if (!video || !validControllerSeekTarget(targetTime)) {
    return Promise.reject(new Error(t("error.seekTarget")));
  }
  if (!audio || !isActiveSplitPlayer(video, audio)) {
    return Promise.reject(new Error(t("error.seekPlayer")));
  }
  const playbackSession = state.hostPlaybackSession;
  if (!playbackSession.readyCommitted) {
    const error = new Error(t("error.seekSession"));
    error.name = "AbortError";
    return Promise.reject(error);
  }
  return new Promise((resolve, reject) => {
    const rejectCancelledSeek = () => {
      const retired = !isCurrentHostPlaybackSession(playbackSession, video, audio);
      const error = new Error(
        retired
          ? t("error.seekRetired")
          : t("error.seekCanceled"),
      );
      if (retired) {
        error.name = "AbortError";
      }
      reject(error);
    };
    const started = beginSplitPlayerSeek(video, audio, {
      resumeAfterSeek: state.localShouldBePlaying,
      targetTime,
      diagnosticAction: "presentation-controller-seek",
      onSettled: (applied) => {
        if (!applied) {
          rejectCancelledSeek();
          return;
        }
        reportPlayerStatus(
          video.dataset.playerItemId || "",
          video,
          playbackSession,
        );
        resolve(true);
      },
    });
    if (!started) {
      rejectCancelledSeek();
    }
  });
}

async function acknowledgeControllerCommand(generation, sequence) {
  const invoke = tauriInvoke("presentation");
  if (typeof invoke !== "function") {
    throw new Error(t("error.presentation"));
  }
  await handlePresentationSession(await invoke("acknowledge_presentation_command", {
    generation,
    sequence,
  }));
  state.presentationLastAppliedCommandSequence = sequence;
}

async function applyControllerCommand(candidate) {
  const envelope = normalizeControllerCommandEnvelope(candidate);
  const session = state.presentationSession;
  if (
    !envelope
    || session.phase !== "active"
    || session.playbackAuthority !== "host"
    || envelope.generation !== session.generation
    || envelope.sequence !== state.presentationLastAppliedCommandSequence + 1
    || envelope.sequence > session.lastAcceptedCommandSequence
  ) {
    return false;
  }
  const programRelativeCommand = ["seekRelative", "seekAbsolute", "nextTrack"].includes(
    envelope.command.type,
  );
  if (programRelativeCommand) {
    const expectedPlaybackGeneration = Number(
      envelope.command.expectedPlaybackGeneration,
    );
    if (
      !Number.isSafeInteger(expectedPlaybackGeneration)
      || expectedPlaybackGeneration < 1
    ) {
      throw new Error(t("error.playbackTarget"));
    }
    const playbackSession = state.hostPlaybackSession;
    if (
      expectedPlaybackGeneration !== state.data?.playback_generation
      || playbackSession?.playbackGeneration !== expectedPlaybackGeneration
      || !isCurrentHostPlaybackSession(playbackSession)
    ) {
      await acknowledgeControllerCommand(envelope.generation, envelope.sequence);
      return false;
    }
  }
  const { video, audio } = activeLocalPlayerElements();
  let cancelledByPlaybackProgramChange = false;
  try {
    switch (envelope.command.type) {
      case "play":
        if (!video || !audio || !setSplitPlaybackIntent(video, audio, true, {
          source: "presentation-controller-play",
        })) {
          throw new Error(t("error.play"));
        }
        break;
      case "pause":
        if (!video || !audio || !setSplitPlaybackIntent(video, audio, false, {
          source: "presentation-controller-pause",
        })) {
          throw new Error(t("error.pause"));
        }
        break;
      case "seekRelative": {
        const deltaSeconds = Number(envelope.command.deltaSeconds);
        if (!Number.isFinite(deltaSeconds) || deltaSeconds === 0 || Math.abs(deltaSeconds) > 600) {
          throw new Error(t("error.relative"));
        }
        const targetTime = Math.max(0, Number(video?.currentTime || 0) + deltaSeconds);
        await seekHostPlayer(video, audio, targetTime);
        break;
      }
      case "seekAbsolute": {
        const targetSeconds = Number(envelope.command.targetSeconds);
        if (!validControllerSeekTarget(targetSeconds)) {
          throw new Error(t("error.absolute"));
        }
        await seekHostPlayer(video, audio, targetSeconds);
        break;
      }
      case "nextTrack": {
        const expectedPlaybackGeneration = envelope.command.expectedPlaybackGeneration;
        const advanced = await requestNextTrack(expectedPlaybackGeneration);
        if (!advanced) {
          if (
            state.data?.playback_generation === expectedPlaybackGeneration
            && state.hostPlaybackSession?.playbackGeneration === expectedPlaybackGeneration
            && isCurrentHostPlaybackSession(state.hostPlaybackSession)
          ) {
            throw new Error(t("error.next"));
          }
          cancelledByPlaybackProgramChange = true;
        }
        break;
      }
      case "setVolume": {
        const volumePercent = Number(envelope.command.volumePercent);
        if (
          !Number.isInteger(volumePercent)
          || volumePercent < 0
          || volumePercent > 500
          || typeof envelope.command.muted !== "boolean"
        ) {
          throw new Error(t("error.volume"));
        }
        await setLocalPlayerVolumeAndMuted(volumePercent / 100, envelope.command.muted, {
          reportError: false,
        });
        break;
      }
      default:
        throw new Error(t("error.command"));
    }
  } catch (error) {
    if (
      error?.name !== "AbortError"
      || (envelope.command.type !== "seekRelative" && envelope.command.type !== "seekAbsolute")
    ) {
      throw error;
    }
    cancelledByPlaybackProgramChange = true;
  }
  await acknowledgeControllerCommand(envelope.generation, envelope.sequence);
  if (cancelledByPlaybackProgramChange) {
    return false;
  }
  publishPresentationPlaybackState().catch((error) => {
    setAppMessage(error?.message || String(error), true);
  });
  return true;
}

function hostPlaybackSessionObservedPlaying(
  session = state.hostPlaybackSession,
  video = session?.video,
  audio = session?.audio,
) {
  return Boolean(
    session
    && session === state.hostPlaybackSession
    && session.readyCommitted
    && session.phase === "playing"
    && session.video === video
    && session.audio === audio
    && isActiveSplitPlayer(video, audio)
    && ((!video.paused && !audio.paused) || audio.bilikaraAudioClock?.hasPlayingTail?.())
  );
}

function presentationPlaybackStateModel(session = state.hostPlaybackSession) {
  const currentItem = state.data?.current_item || null;
  const { video, audio } = activeLocalPlayerElements();
  const media = video || activePrimaryVideoElement();
  const duration = Number(media?.duration);
  const currentTime = Number(media?.currentTime);
  const volumeSource = audio || media;
  return {
    playbackGeneration: session?.playbackGeneration ?? null,
    itemIdentity: currentItem?.id ? String(currentItem.id) : null,
    title: String(currentItem?.display_title || currentItem?.title || t("player.noSong")),
    paused: audio
      ? !hostPlaybackSessionObservedPlaying(session, video, audio)
      : !media || Boolean(media.paused),
    currentTimeSeconds: Number.isFinite(currentTime) && currentTime >= 0 ? currentTime : 0,
    durationSeconds: Number.isFinite(duration) && duration >= 0 ? duration : null,
    volumePercent: Math.round(
      Math.max(0, Math.min(5, Number(volumeSource?.bilikaraVolume ?? volumeSource?.volume ?? state.localPlayerVolume))) * 100,
    ),
    muted: Boolean(volumeSource?.muted ?? state.localPlayerMuted),
    canSkip: Boolean(currentItem) && !state.localAdvanceInFlight,
  };
}

function presentationHostAnnouncementSnapshot() {
  const currentItem = state.data?.current_item || null;
  const playlist = Array.isArray(state.data?.playlist) ? state.data.playlist : [];
  const announcementItems = playlist.slice(0, 3).map((item) => ({
    identity: String(item?.item_incarnation_id || item?.id || ""),
    title: delayOverlayTitleForItem(item),
    requester: String(item?.requester_name || ""),
    durationSeconds: durationSecondsForItem(item),
    cacheStatus: presentationCacheStatusForItem(item),
  }));
  const snapshotKey = JSON.stringify({
    presentationGeneration: Number(state.presentationSession?.generation || 0),
    playbackGeneration: Number(state.data?.playback_generation || 0),
    currentItemIdentity: String(
      currentItem?.item_incarnation_id || currentItem?.id || "",
    ),
    announcementItems,
    language: state.language,
  });
  if (
    snapshotKey === state.presentationHostAnnouncementKey
    && state.presentationHostAnnouncementModel
  ) {
    return state.presentationHostAnnouncementModel;
  }

  const primaryItem = playlist[0] || null;
  const followItems = playlist.slice(1, 3);
  state.presentationHostAnnouncementKey = snapshotKey;
  state.presentationHostAnnouncementModel = {
    visible: true,
    heading: t("player.followingQueue"),
    countdownLabel: "",
    deadline: 0,
    durationMs: 1000,
    title: delayOverlayTitleForItem(primaryItem, t("player.prepareNext")),
    requester: primaryItem?.requester_name || "—",
    duration: primaryItem
      ? formatDurationSeconds(durationSecondsForItem(primaryItem))
      : "—",
    cacheStatus: presentationCacheStatusForItem(primaryItem),
    queueHeading: "",
    rows: followItems.map((item) => ({
      title: delayOverlayTitleForItem(item),
      requester: item?.requester_name || "—",
      duration: formatDurationSeconds(durationSecondsForItem(item)),
      cacheStatus: presentationCacheStatusForItem(item),
    })),
    emptyText: "",
    remainingText: "",
    totalText: "",
  };
  return state.presentationHostAnnouncementModel;
}

function renderPresentationHostAnnouncement() {
  const renderer = presentationRendererApi();
  if (!renderer || !elements.presentationHostAnnouncement) {
    return null;
  }
  const overlay = renderer.ensureOverlay(elements.presentationHostAnnouncement);
  if (!overlay) {
    return null;
  }
  overlay.classList.add("presentation-host-next-song-overlay");
  const model = presentationHostAnnouncementSnapshot();
  if (overlay.bilikaraPresentationModel !== model) {
    renderer.renderOverlay(overlay, model, {
      manageVisibility: true,
      now: 0,
      primaryIndex: state.data?.playlist?.length ? 1 : null,
    });
    overlay.bilikaraPresentationModel = model;
  }
  return overlay;
}

function formatPresentationHostClock(seconds) {
  const normalized = Math.max(0, Math.floor(Number(seconds || 0)));
  const hours = Math.floor(normalized / 3600);
  const minutes = Math.floor((normalized % 3600) / 60);
  const remainder = normalized % 60;
  if (hours > 0) {
    return `${hours}:${String(minutes).padStart(2, "0")}:${String(remainder).padStart(2, "0")}`;
  }
  return `${minutes}:${String(remainder).padStart(2, "0")}`;
}

function paintPresentationHostProgress(currentSeconds, durationSeconds) {
  const progress = elements.presentationHostProgress;
  const duration = Number.isFinite(Number(durationSeconds)) && Number(durationSeconds) > 0
    ? Number(durationSeconds)
    : 0;
  const current = duration > 0
    ? Math.max(0, Math.min(duration, Number(currentSeconds || 0)))
    : 0;
  if (progress) {
    const nextMax = String(duration || 1);
    const nextValue = String(current);
    if (progress.max !== nextMax) {
      progress.max = nextMax;
    }
    if (progress.value !== nextValue) {
      progress.value = nextValue;
    }
    const percent = duration > 0 ? (current / duration) * 100 : 0;
    setRangeFillPercent(progress, percent);
    const ariaValueText = duration > 0
      ? `${formatPresentationHostClock(current)} / ${formatPresentationHostClock(duration)}`
      : "—";
    if (progress.getAttribute("aria-valuetext") !== ariaValueText) {
      progress.setAttribute("aria-valuetext", ariaValueText);
    }
  }
  setTextContent(elements.presentationHostCurrentTime, formatPresentationHostClock(current));
  setTextContent(
    elements.presentationHostDuration,
    duration > 0 ? formatPresentationHostClock(duration) : "—",
  );
}

function usesIosApplicationTransport() {
  return document.documentElement.dataset.nativeHost === "true"
    && document.documentElement.dataset.hostPlatform === "ios";
}

function renderPresentationHostSurface(session = state.hostPlaybackSession) {
  const network = ["purek","native"].includes(state.data?.media_output?.target);
  const output = state.data?.media_output;
  const preview=state.nativeOutputPreview?.video();
  if(preview)preview.muted=presentationCompositionActive();
  const active = network || (typeof presentationCompositionActive === "function"
    ? presentationCompositionActive()
    : false);
  // Native engines have no WebView video controls; every one of them uses
  // the shared transport row (GStreamer on Linux included).
  const showTransport = active || ["android", "ios", "macos", "windows", "gstreamer"].includes(session?.engine);
  const layoutChanged = document.body?.classList.contains("is-presentation-control-host") !== active
    || Boolean(elements.presentationHostControls && elements.presentationHostControls.hidden === showTransport);
  document.body?.classList.toggle("is-presentation-control-host", active);
  if (layoutChanged && typeof schedulePersistentStageMeasurement === "function") schedulePersistentStageMeasurement();
  // Entering or leaving dual-screen moves a native picture between windows.
  if (layoutChanged) state.nativeSurfaceTracker?.refresh();
  const currentItem = state.data?.current_item || null;
  const playback = network ? {
    paused: !output.desired_playing,
    currentTimeSeconds: output.position,
    durationSeconds: output.duration,
    canSkip: Boolean(currentItem),
  } : presentationPlaybackStateModel(session);
  const busy = state.presentationHostControlBusy || (network && (output.busy || globalThis.BilikaraMediaOutput?.busy?.()));
  if (elements.presentationHostAnnouncement) {
    elements.presentationHostAnnouncement.hidden = !active;
    elements.presentationHostAnnouncement.setAttribute("aria-hidden", String(!active));
    if (active) {
      renderPresentationHostAnnouncement();
    }
  }
  if (elements.presentationHostControls) {
    elements.presentationHostControls.hidden = !showTransport;
  }
  const playLabel = playback.paused ? t("controller.play") : t("controller.pause");
  setTextContent(
    elements.presentationHostPlay?.querySelector("[data-presentation-host-play-label]"),
    playLabel,
  );
  if (elements.presentationHostPlay) {
    elements.presentationHostPlay.setAttribute("aria-label", playLabel);
    elements.presentationHostPlay.setAttribute("title", playLabel);
    elements.presentationHostPlay.setAttribute("aria-pressed", String(!playback.paused));
    elements.presentationHostPlay.classList.toggle("is-playing", !playback.paused);
    elements.presentationHostPlay.classList.toggle("is-paused", playback.paused);
    elements.presentationHostPlay
      .querySelector('[data-presentation-host-icon="play"]')
      ?.classList.toggle("hidden", !playback.paused);
    elements.presentationHostPlay
      .querySelector('[data-presentation-host-icon="pause"]')
      ?.classList.toggle("hidden", playback.paused);
  }
  const hasPlayableMedia = Boolean(
    showTransport
    && currentItem
    && (network || (session?.readyCommitted
      && isCurrentHostPlaybackSession(session, session.video, session.audio))),
  );
  if (elements.presentationHostPlay) {
    elements.presentationHostPlay.disabled = !(hasPlayableMedia || (showTransport && canRetryHostPlaybackReadiness(session)))
      || busy;
  }
  const durationAvailable = Number(playback.durationSeconds || 0) > 0;
  for (const button of [elements.presentationHostBack, elements.presentationHostForward]) {
    if (button) {
      button.disabled = !hasPlayableMedia
        || busy;
    }
  }
  if (elements.presentationHostProgress) {
    elements.presentationHostProgress.disabled = !hasPlayableMedia
      || !durationAvailable
      || busy;
    elements.presentationHostProgress.setAttribute("aria-label",t(network?"mediaOutput.seek":"controller.seek"));
  }
  if (!state.presentationHostProgressScrubbing) {
    paintPresentationHostProgress(
      playback.currentTimeSeconds,
      playback.durationSeconds,
    );
  }
  if (elements.presentationHostNext) {
    elements.presentationHostNext.disabled = !active
      || !playback.canSkip
      || busy;
  }
  playbackRestartMenu?.refresh();
}

function publishPresentationPlaybackState(session = state.hostPlaybackSession, { force = false } = {}) {
  const invoke = tauriInvoke("presentation");
  const capturedVideo = session?.video;
  const capturedAudio = session?.audio;
  if (typeof publishPresentationOutputState === "function") {
    publishPresentationOutputState(session);
  }
  if (typeof elements !== "undefined" && typeof renderPresentationHostSurface === "function") {
    renderPresentationHostSurface(session);
  }
  if (
    typeof invoke !== "function"
    || !["activating", "active"].includes(state.presentationSession.phase)
    || (session && !session.readyCommitted)
    || (
      session
      && !isCurrentHostPlaybackSession(session, capturedVideo, capturedAudio)
    )
  ) {
    return Promise.resolve(null);
  }
  const playbackState = presentationPlaybackStateModel(session);
  const signature = JSON.stringify({
    generation: state.presentationSession.generation,
    playbackGeneration: session?.playbackGeneration ?? null,
    playbackProgram: session?.playbackProgram ?? null,
    playbackState: { ...playbackState, currentTimeSeconds: Math.floor(playbackState.currentTimeSeconds) },
  });
  if (!force && signature === state.presentationPlaybackPublishSignature) {
    return state.presentationPlaybackPublishPromise || Promise.resolve(null);
  }
  state.presentationPlaybackPublishSignature = signature;
  playbackState.revision = ++state.presentationPlaybackRevision;
  const generation = state.presentationSession.generation;
  const previous = state.presentationPlaybackPublishPromise || Promise.resolve();
  const pending = previous
    .catch(() => {})
    .then(() => {
      if (
        state.presentationSession.generation !== generation
        || state.presentationPlaybackPublishSignature !== signature
        || (
          session
            ? !isCurrentHostPlaybackSession(session, capturedVideo, capturedAudio)
            : state.hostPlaybackSession !== session
        )
      ) {
        return null;
      }
      return invoke("publish_presentation_playback_state", {
        generation,
        playbackState,
      });
    })
    .catch((error) => {
      if (
        state.presentationSession.generation === generation
        && state.presentationPlaybackPublishSignature === signature
        && (
          session
            ? isCurrentHostPlaybackSession(session, capturedVideo, capturedAudio)
            : state.hostPlaybackSession === session
        )
      ) {
        state.presentationPlaybackPublishSignature = "";
      }
      throw error;
    });
  const tracked = pending.finally(() => {
    if (state.presentationPlaybackPublishPromise === tracked) {
      state.presentationPlaybackPublishPromise = null;
    }
  });
  state.presentationPlaybackPublishPromise = tracked;
  return tracked;
}

function tauriEventListen(capability = "desktop") {
  if (capability === "presentation" && (window.BilikaraNativePresentation || window.BilikaraAndroidPresentation)) return (window.BilikaraNativePresentation || window.BilikaraAndroidPresentation).listen;
  if (typeof document !== "undefined" && document.documentElement?.dataset?.nativeHost === "true" && document.documentElement?.dataset?.hostPlatform !== "desktop") return null;
  return window.__TAURI__?.event?.listen || null;
}

function teardownLocalPresentationListeners() {
  stopPresentationOutputHeartbeat();
  state.presentationUnlisteners.splice(0).forEach((unlisten) => {
    try {
      unlisten();
    } catch {
      // The native listener may already have been released with the WebView.
    }
  });
  state.presentationListenersReady = false;
  document.removeEventListener("pointermove", handlePresentationPointerMove);
  clearPresentationCursorTimer();
}

async function initializeLocalPresentation() {
  const invoke = tauriInvoke("presentation");
  const listen = tauriEventListen("presentation");
  if (typeof invoke !== "function" || typeof listen !== "function") {
    renderPresentationOutputControl();
    return;
  }
  if (state.presentationListenersReady) {
    return;
  }
  state.presentationListenersReady = true;
  document.addEventListener("pointermove", handlePresentationPointerMove);
  try {
    const unlistenSession = await listen("bilikara-presentation-state", (event) => {
      handlePresentationSession(event?.payload?.session).catch((error) => {
        setAppMessage(error?.message || String(error), true);
      });
    });
    const unlistenComposition = await listen(
      "bilikara-presentation-host-composition",
      (event) => {
        applyPresentationComposition(event?.payload).catch((error) => {
          setAppMessage(error?.message || String(error), true);
        });
      },
    );
    const unlistenCommand = await listen("bilikara-presentation-host-command", (event) => {
      const commandGeneration = Number(event?.payload?.generation);
      const pending = state.presentationCommandApplyPromise
        .catch(() => {})
        .then(() => applyControllerCommand(event?.payload));
      state.presentationCommandApplyPromise = pending;
      pending.catch(async (error) => {
        setAppMessage(error?.message || String(error), true);
        if (
          !Number.isSafeInteger(commandGeneration)
          || state.presentationSession.phase !== "active"
          || state.presentationSession.generation !== commandGeneration
        ) {
          return;
        }
        try {
          await handlePresentationSession(await invoke("deactivate_local_presentation", {
            generation: commandGeneration,
          }));
        } catch (recoveryError) {
          setAppMessage(recoveryError?.message || String(recoveryError), true);
        }
      });
    });
    // A newly loaded audience page asks for the current output through the shell.
    const unlistenOutputRequest = await listen("bilikara-presentation-output-request", (event) => {
      if (Number(event?.payload?.generation) === state.presentationSession.generation) {
        publishPresentationOutputState(undefined, { force: true });
      }
    });
    state.presentationUnlisteners.push(
      unlistenSession,
      unlistenComposition,
      unlistenCommand,
      unlistenOutputRequest,
    );
    if ((window.BilikaraNativePresentation || window.BilikaraAndroidPresentation)) {
      state.presentationUnlisteners.push(await listen("displays-changed", event => {
        applyPresentationDisplayInfo(event.payload);
      }));
    }
    await handlePresentationSession(await invoke("get_presentation_session"));
    await refreshPresentationDisplays();
  } catch (error) {
    teardownLocalPresentationListeners();
    state.presentationDisplayError = error?.message || String(error);
    renderPresentationOutputControl();
  }
}

function syncPlayerFullscreenExpandedWidth() {
  const control = elements.playerFullscreenControl;
  const button = elements.playerFullscreenButton;
  const label = button?.querySelector(".fullscreen-exit-hover-label");
  const exitIcon = button?.querySelector(".fullscreen-exit-icon");
  if (!control || !button || !label || !exitIcon) {
    return;
  }
  const buttonStyle = getComputedStyle(button);
  const iconStyle = getComputedStyle(exitIcon);
  const controlStyle = getComputedStyle(control);
  const number = (value) => Number.parseFloat(value) || 0;
  const labelWidth = Math.max(label.scrollWidth, label.getBoundingClientRect().width);
  const expandedWidth = Math.ceil(
    number(buttonStyle.paddingLeft)
      + number(buttonStyle.paddingRight)
      + number(buttonStyle.borderLeftWidth)
      + number(buttonStyle.borderRightWidth)
      + number(iconStyle.width)
      + number(controlStyle.getPropertyValue("--fullscreen-action-label-gap"))
      + labelWidth,
  );
  control.style.setProperty(
    "--fullscreen-action-expanded-width",
    `${Math.max(112, expandedWidth)}px`,
  );
  control.style.setProperty(
    "--fullscreen-action-label-width",
    `${Math.ceil(labelWidth)}px`,
  );
}

function renderPlayerFullscreenButton() {
  const button = elements.playerFullscreenButton;
  if (!button) {
    return;
  }
  const active = isPlayerPanelFullscreen();
  const enabled = canTogglePlayerFullscreen();
  const label = active ? t("player.fullscreenExit") : t("player.fullscreen");
  const title = enabled
    ? (active ? t("player.fullscreenExit") : t("player.fullscreenEnterLabel"))
    : supportsPlayerFullscreen()
      ? t("player.fullscreenDisabled")
      : t("player.fullscreenUnsupported");
  const signature = JSON.stringify({ active, enabled, label, title });

  if (signature === state.playerFullscreenButtonRenderSignature) {
    return;
  }
  state.playerFullscreenButtonRenderSignature = signature;

  if (button.disabled !== !enabled) {
    button.disabled = !enabled;
  }
  setTextContent(elements.playerFullscreenLabel, label);
  setElementAttribute(button, "aria-pressed", String(active));
  setElementAttribute(button, "aria-label", active ? t("player.fullscreenExit") : title);
  setElementTitle(button, active ? "" : title);
  syncPlayerFullscreenExpandedWidth();
  if (!active) {
    setPlayerFullscreenRemotePinned(false);
  }
}

function setPlayerFullscreenRemotePinned(pinned) {
  state.playerFullscreenRemotePinned = Boolean(pinned) && isPlayerPanelFullscreen();
  elements.androidFullscreenRemoteButton?.setAttribute("aria-expanded", String(state.playerFullscreenRemotePinned));
  elements.playerFullscreenControl?.classList.toggle(
    "is-qr-pinned",
    state.playerFullscreenRemotePinned,
  );
}

function requestElementFullscreen(element) {
  if (!element) {
    return Promise.resolve(false);
  }
  if (typeof element.requestFullscreen === "function") {
    return element.requestFullscreen().then(() => true).catch(() => false);
  }
  if (typeof element.webkitRequestFullscreen === "function") {
    element.webkitRequestFullscreen();
    return Promise.resolve(true);
  }
  return Promise.resolve(false);
}

function exitDocumentFullscreen() {
  if (typeof document.exitFullscreen === "function") {
    return document.exitFullscreen().then(() => true).catch(() => false);
  }
  if (typeof document.webkitExitFullscreen === "function") {
    document.webkitExitFullscreen();
    return Promise.resolve(true);
  }
  return Promise.resolve(false);
}

async function togglePlayerFullscreen() {
  if (!canTogglePlayerFullscreen()) {
    return;
  }
  const entering = !isPlayerPanelFullscreen();
  fullscreenControlHover.reset();
  setPlayerFullscreenRemotePinned(false);
  hideMountedPlayerControls();
  state.playerFullscreenTransitioning = true;
  state.playerFullscreenRevision += 1;
  const revision = state.playerFullscreenRevision;
  renderPlayerFullscreenButton();
  try {
    let changed;
    const iosPlatform = iosPlayerFullscreenPlatform();
    if (iosPlatform || typeof tauriInvoke() === "function") {
      // Desktop has one native fullscreen owner, just like dual-screen output.
      // DOM fullscreen also drives the WebView2 window and must not race it.
      // Hide windowed chrome before the OS expands the window. Keep fullscreen
      // chrome during exit until native restoration finishes, and roll back failures.
      if (entering) {
        document.body?.classList.add("is-tauri-fullscreen-active");
      }
      changed = iosPlatform
        ? await iosPlatform.setPlayerFullscreen(entering).catch(() => false)
        : await setTauriWindowFullscreen(entering);
      if (revision !== state.playerFullscreenRevision) return;
      if (changed || entering) {
        const active = changed ? entering : !entering;
        elements.playerPanel?.classList.remove("is-native-transport-revealed");
        elements.playerPanel?.classList.toggle("is-tauri-fullscreen", active);
        document.body?.classList.toggle("is-tauri-fullscreen-active", active);
      }
    } else if (!entering) {
      changed = await exitDocumentFullscreen();
    } else {
      const activeFullscreen = fullscreenElement();
      if (activeFullscreen && activeFullscreen !== elements.playerPanel) {
        await exitDocumentFullscreen();
      }
      changed = await requestElementFullscreen(elements.playerPanel);
    }
    if (!changed) setAppMessage(t("player.fullscreenFailed"), true);
    if (changed) {
      handleFullscreenChange();
      state.performanceRecording?.geometryChanged();
    }
  } catch {
    setAppMessage(t("player.fullscreenFailed"), true);
  } finally {
    state.playerFullscreenTransitioning = false;
    state.playerFullscreenInteraction?.sync();
    renderPlayerFullscreenButton();
  }
}

async function syncNativePlayerFullscreen(appWindow) {
  if (state.playerFullscreenTransitioning
      || !elements.playerPanel?.classList.contains("is-tauri-fullscreen")
      || typeof appWindow?.isFullscreen !== "function") return;
  const revision = state.playerFullscreenRevision;
  try {
    const active = await appWindow.isFullscreen();
    if (!active && !state.playerFullscreenTransitioning && revision === state.playerFullscreenRevision) {
      elements.playerPanel.classList.remove("is-tauri-fullscreen", "is-native-transport-revealed");
      document.body?.classList.remove("is-tauri-fullscreen-active");
      handleFullscreenChange();
    }
  } catch {
    // A failed native read is not evidence that the OS left fullscreen.
  }
}

function handleNativePlayerFullscreenEscape(event) {
  if (event.key !== "Escape" || !elements.playerPanel?.classList.contains("is-tauri-fullscreen")) return;
  event.preventDefault();
  void togglePlayerFullscreen();
}

function clearPlayerFrameClickTimer(session = state.hostPlaybackSession) {
  if (!session?.frameClickTimer) {
    return;
  }
  window.clearTimeout(session.frameClickTimer);
  session.frameClickTimer = null;
}

function clearLocalPlayerControlsHideTimer() {
  state.localPlayerControlsHideGeneration = (state.localPlayerControlsHideGeneration || 0) + 1;
  if (state.localPlayerControlsHideTimer === null) {
    return;
  }
  window.clearTimeout(state.localPlayerControlsHideTimer);
  state.localPlayerControlsHideTimer = null;
}

function mountedLocalVideoElement() {
  const session = state.hostPlaybackSession;
  return isCurrentHostPlaybackSession(session, session?.video, session?.audio)
    ? session.video
    : null;
}

function hidePlayerControls(video) {
  if (!video) {
    return;
  }
  video.controls = false;
  video.removeAttribute("controls");
  video.bilikaraInlineControls?.hide();
}

function hideMountedPlayerControls() {
  clearLocalPlayerControlsHideTimer();
  hidePlayerControls(mountedLocalVideoElement());
}

function scheduleMountedPlayerControlsHide() {
  clearLocalPlayerControlsHideTimer();
  const video = mountedLocalVideoElement();
  if (!video || (!video.controls && (!video.bilikaraInlineControls || video.bilikaraInlineControls.element.hidden))) {
    return;
  }
  // Mobile UA-shadow controls consume thumb events before the page sees
  // them. Let the WebView fade its own controls instead of removing the entire
  // controls attribute on a timer and aborting an in-progress native drag.
  if (isAndroidNativePlaybackRuntime() || globalThis.document?.documentElement?.dataset?.hostPlatform === "ios") return;
  const hideGeneration = state.localPlayerControlsHideGeneration;
  const hideTimer = window.setTimeout(() => {
    if (
      state.localPlayerControlsHideTimer !== hideTimer
      || state.localPlayerControlsHideGeneration !== hideGeneration
      || mountedLocalVideoElement() !== video
    ) {
      return;
    }
    state.localPlayerControlsHideTimer = null;
    if (state.playerFullscreenInteraction?.holdingPointer()
      || video.bilikaraInlineControls?.element.contains(document.activeElement)) {
      scheduleMountedPlayerControlsHide();
      return;
    }
    hidePlayerControls(video);
  }, playerControlsAutoHideMs);
  state.localPlayerControlsHideTimer = hideTimer;
}

function revealMountedPlayerControlsForUserInteraction(event) {
  if (presentationCompositionActive() || state.playerFullscreenTransitioning) {
    hideMountedPlayerControls();
    return;
  }
  // Incidental focus/hover is not permission to show controls, but must not
  // dismiss controls already revealed by the preceding pointerdown either.
  const inline = globalThis.document?.documentElement?.dataset?.hostPlatform === "ios";
  if (inline && ["pointerenter", "pointermove", "pointerdown", "touchstart"].includes(event?.type)) return;
  if (isPlayerPanelFullscreen() && !(inline && event?.type === "click")
    && !state.playerFullscreenInteraction?.allowsReveal(event)) return;
  const video = mountedLocalVideoElement();
  if (!video) {
    return;
  }
  // After the first tap, WebKit owns the visibility of its system overlay.
  // Reapplying the controls attribute on every bubbled tap reveals it again
  // just as the UA tries to hide it. Native seek/play gestures keep ownership.
  if (inline && video.controls) return;
  const { video: splitVideo, audio } = activeLocalPlayerElements();
  if (
    !inline && audio
    && splitVideo === video
    && (
      state.localPlaybackStartState === "pending"
      || state.localPlaybackStartState === "starting"
    )
  ) {
    hideMountedPlayerControls();
    return;
  }
  video.controls = true;
  video.setAttribute("controls", "");
  scheduleMountedPlayerControlsHide();
}

function toggleMountedLocalPlayback() {
  if (frontendPlaybackMode(state.data?.playback_mode) !== "local" || !state.data?.current_item) {
    return false;
  }
  if (isLocalAdvanceHoldingItem(state.data.current_item.id)) {
    return true;
  }
  const video = activePrimaryVideoElement();
  if (!video) {
    return false;
  }
  const { audio } = activeLocalPlayerElements();
  if (audio) {
    if (
      requestSplitPlaybackStartFromUserGesture(
        video,
        audio,
        "player-toggle-start-intent",
      )
    ) {
      return true;
    }
    setSplitPlaybackIntent(video, audio, !state.localShouldBePlaying, {
      source: "player-toggle-intent",
      userGesture: true,
    });
    return true;
  }
  if (video.paused) {
    state.localShouldBePlaying = true;
    if (audio) {
      syncSplitPlayer(video, audio, currentAvOffsetSeconds(), true);
    } else {
      video.play().catch(() => {});
    }
  } else {
    state.localShouldBePlaying = false;
    video.pause();
  }
  return true;
}

async function handlePresentationHostControl(action, button) {
  const network = networkOutputOwnsPlayback();
  if (
    (!network && !presentationCompositionActive() && !usesIosApplicationTransport() && !["android", "ios", "macos", "windows"].includes(state.hostPlaybackSession?.engine))
    || state.presentationHostControlBusy
    || (network && (state.data.media_output.busy || globalThis.BilikaraMediaOutput?.busy?.()))
    || !button
  ) {
    return;
  }
  const session = state.hostPlaybackSession;
  const { video, audio } = activeLocalPlayerElements();
  state.presentationHostControlBusy = true;
  button.setAttribute("aria-busy", "true");
  renderPresentationHostSurface(session);
  try {
    if (network) {
      const item = state.data?.current_item;
      const command = {toggle:"toggle-play",seek:"seek-absolute","seek-relative":"seek-relative",next:"next-track"}[action];
      if (!item || !command) return;
      const body = {action:command,item_id:item.id,playback_generation:state.data.playback_generation};
      if (action === "seek") body.target_seconds = Number(elements.presentationHostProgress?.value || 0);
      if (action === "seek-relative") body.delta_seconds = Number(button.dataset.delta || 0);
      const outcome = await apiPostExactStateCommand("/api/player/control",body);
      if (outcome.snapshotAccepted) render();
      return;
    }
    if (action === "toggle") {
      toggleMountedLocalPlayback();
    } else if (action === "seek" || action === "seek-relative") {
      if (!video) return;
      const duration = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : Number.POSITIVE_INFINITY;
      const requestedTime = action === "seek-relative"
        ? Number(video.currentTime || 0) + Number(button.dataset.delta || 0)
        : Number(elements.presentationHostProgress?.value || 0);
      const targetTime = Math.max(
        0,
        Math.min(requestedTime, duration),
      );
      if (audio) {
        beginSplitPlayerSeek(video, audio, {
          resumeAfterSeek: state.localShouldBePlaying,
          targetTime,
          diagnosticAction: "presentation-host-seek",
          onSettled: (applied) => {
            if (applied) reportPlayerStatus(state.data?.current_item?.id || "", video, session);
          },
        });
      } else {
        setMediaCurrentTime(video, targetTime);
      }
    } else if (action === "next") {
      await requestNextTrack(state.data?.playback_generation ?? null);
    }
    publishPresentationPlaybackState(session).catch(() => {});
  } finally {
    state.presentationHostProgressScrubbing = false;
    state.presentationHostControlBusy = false;
    button.removeAttribute("aria-busy");
    renderPresentationHostSurface();
  }
}

function queuePlayerFrameSingleClick() {
  const session = state.hostPlaybackSession;
  const video = session?.video;
  const audio = session?.audio;
  if (!isCurrentHostPlaybackSession(session, video, audio)) {
    return false;
  }
  clearPlayerFrameClickTimer(session);
  let clickTimer = null;
  clickTimer = window.setTimeout(() => {
    if (session.frameClickTimer !== clickTimer) {
      return;
    }
    session.frameClickTimer = null;
    if (!isCurrentHostPlaybackSession(session, video, audio)) {
      return;
    }
    toggleMountedLocalPlayback();
  }, playerClickDelayMs);
  session.frameClickTimer = clickTimer;
  return true;
}

async function handlePlayerFrameDoubleClick() {
  clearPlayerFrameClickTimer();
  if (!canTogglePlayerFullscreen()) {
    return;
  }
  if (!state.data?.current_item && !isPlayerPanelFullscreen()) {
    return;
  }
  await togglePlayerFullscreen();
  renderPlayerFullscreenButton();
}

function readLocalNumber(key, fallbackValue) {
  try {
    const rawValue = window.localStorage?.getItem(key);
    if (rawValue == null) {
      return fallbackValue;
    }
    const numeric = Number(rawValue);
    return Number.isFinite(numeric) ? numeric : fallbackValue;
  } catch {
    return fallbackValue;
  }
}

function readLocalBoolean(key, fallbackValue) {
  try {
    const rawValue = window.localStorage?.getItem(key);
    if (rawValue == null) {
      return fallbackValue;
    }
    return rawValue === "true";
  } catch {
    return fallbackValue;
  }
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

function hydrateLocalPreferences() {
  state.localPlayerVolume = Math.max(
    0,
    Math.min(5, readLocalNumber(storageKeys.playerVolume, state.localPlayerVolume)),
  );
  state.localPlayerMuted = readLocalBoolean(storageKeys.playerMuted, state.localPlayerMuted);
  state.updateAutomaticEnabled = readLocalBoolean(
    storageKeys.updateAutomatic,
    state.updateAutomaticEnabled,
  );
  state.updatePreviewEnabled = readLocalBoolean(storageKeys.updatePreview, state.updatePreviewEnabled);

  // Hydrate and apply theme
  state.theme = normalizeTheme(readLocalString(storageKeys.theme, state.theme));
  applyTheme(state.theme);
}

async function hydrateNativeUpdatePreferences() {
  const store = globalThis.BilikaraHostUpdates?.preferences;
  if (!store) return;
  const saved = await store.load();
  if (saved === null) {
    // Migrate choices from this origin once, before the first automatic check.
    await store.save({automatic: state.updateAutomaticEnabled, preview: state.updatePreviewEnabled});
  } else {
    if (!saved || Object.keys(saved).length !== 2 || typeof saved.automatic !== "boolean" || typeof saved.preview !== "boolean") {
      throw new Error(t("service.updatePreferencesFailed"));
    }
    state.updateAutomaticEnabled = saved.automatic;
    state.updatePreviewEnabled = saved.preview;
    writeLocalPreference(storageKeys.updateAutomatic, saved.automatic);
    writeLocalPreference(storageKeys.updatePreview, saved.preview);
  }
}

async function saveUpdatePreference(control, key) {
  if (state.updatePreferenceSaveInFlight) return false;
  const checked = Boolean(control.checked);
  state.updatePreferenceSaveInFlight = true;
  control.setAttribute("aria-busy", "true");
  renderUpdatePreviewControl();
  try {
    await state.updatePreferencesHydration;
    const preferences = {
      automatic: key === "automatic" ? checked : state.updateAutomaticEnabled,
      preview: key === "preview" ? checked : state.updatePreviewEnabled,
    };
    await globalThis.BilikaraHostUpdates?.preferences?.save(preferences);
    state.updateAutomaticEnabled = preferences.automatic;
    state.updatePreviewEnabled = preferences.preview;
    writeLocalPreference(storageKeys.updateAutomatic, preferences.automatic);
    writeLocalPreference(storageKeys.updatePreview, preferences.preview);
    return true;
  } catch {
    state.updateAutomaticEnabled = false;
    setAppMessage(t("service.updatePreferencesFailed"), true);
    return false;
  } finally {
    state.updatePreferenceSaveInFlight = false;
    control.removeAttribute("aria-busy");
    renderUpdatePreviewControl();
  }
}

function normalizeRequestSubview(value, fallback = "quick") {
  const candidate = String(value || "").trim().toLowerCase();
  return ["quick", "search", "discover", "sources"].includes(candidate)
    ? candidate
    : fallback;
}

function normalizeSearchMode(value, fallback = "shared") {
  const candidate = String(value || "").trim().toLowerCase();
  return ["shared", "local"].includes(candidate) ? candidate : fallback;
}

function normalizeDiscoverMode(value, fallback = "categories") {
  const candidate = String(value || "").trim().toLowerCase();
  return ["categories", "name", "artist"].includes(candidate) ? candidate : fallback;
}

function normalizeSourcesMode(value, fallback = "uids") {
  const candidate = String(value || "").trim().toLowerCase();
  return ["uids", "favorites"].includes(candidate) ? candidate : fallback;
}

function setRequestPanelVisibility(panel, visible) {
  if (!panel) {
    return;
  }
  panel.hidden = !visible;
  panel.inert = !visible;
  panel.setAttribute("aria-hidden", String(!visible));
}

function activeRequestScrollOwner() {
  const subview = normalizeRequestSubview(state.requestSubview);
  if (subview === "search") {
    return normalizeSearchMode(state.searchMode) === "shared"
      ? elements.sharedSearchResults
      : elements.searchResults;
  }
  if (subview === "discover") {
    if (state.catalogAdvancedTool) {
      return elements.catalogAdvancedView;
    }
    if (elements.requestWorkspace?.dataset.resultScrollOwner === "panel") return elements.requestWorkspace;
    const mode = normalizeDiscoverMode(state.discoverMode);
    if (mode === "categories") {
      return state.categoryBrowseLevel === "detail"
        ? elements.discoverCategoriesPanel?.querySelector("[data-category-browse-results]")
        : elements.discoverCategoriesPanel?.querySelector("[data-category-browser-home]");
    }
    const panel = mode === "artist"
      ? elements.discoverArtistPanel
      : elements.discoverNamePanel;
    return normalizedD1BrowseLevel(d1BrowseModeState(mode).level) === "items"
      ? panel?.querySelector("[data-d1-browse-results]")
      : panel?.querySelector("[data-d1-browse-tags]");
  }
  if (subview === "sources") {
    const mode = normalizeSourcesMode(state.sourcesMode);
    if (mode === "favorites") {
      return state.favlistBrowseSelectedFolderId ? elements.favlistSongResults : elements.sourcesFavoritesScroll;
    }
    return state.followBrowseSelectedUid
      ? elements.followSongResults
      : elements.sourcesFollowedScroll;
  }
  return null;
}

function normalizedD1BrowseLevel(value) {
  return ["alphabet", "tags", "items"].includes(value) ? value : "alphabet";
}

function rememberDiscoverHierarchyScrollPosition(owner = activeRequestScrollOwner(), mode = state.discoverMode) {
  const normalizedMode = normalizeDiscoverMode(mode);
  if (!owner) {
    return;
  }
  const scrollTop = Math.max(0, Number(owner.scrollTop || 0));
  if (normalizedMode === "categories") {
    const level = state.categoryBrowseLevel === "detail" ? "detail" : "home";
    state.categoryBrowseScrollPositions[level] = scrollTop;
  } else {
    const modeState = d1BrowseModeState(normalizedMode);
    const level = normalizedD1BrowseLevel(modeState.level);
    modeState.scrollPositions[level] = scrollTop;
  }
  state.requestScrollPositions.discover[normalizedMode] = scrollTop;
}

function discoverHierarchyScrollPosition(mode = state.discoverMode) {
  const normalizedMode = normalizeDiscoverMode(mode);
  if (normalizedMode === "categories") {
    const level = state.categoryBrowseLevel === "detail" ? "detail" : "home";
    return Math.max(0, Number(state.categoryBrowseScrollPositions[level] || 0));
  }
  const modeState = d1BrowseModeState(normalizedMode);
  const level = normalizedD1BrowseLevel(modeState.level);
  return Math.max(0, Number(modeState.scrollPositions[level] || 0));
}

function rememberRequestScrollPosition() {
  const owner = activeRequestScrollOwner();
  if (!owner) {
    return;
  }
  const subview = normalizeRequestSubview(state.requestSubview);
  if (subview === "discover") {
    rememberDiscoverHierarchyScrollPosition(owner);
    return;
  }
  const mode = subview === "search"
    ? normalizeSearchMode(state.searchMode)
    : subview === "discover"
      ? normalizeDiscoverMode(state.discoverMode)
      : subview === "sources"
        ? normalizeSourcesMode(state.sourcesMode)
        : "";
  if (mode && state.requestScrollPositions?.[subview]) {
    state.requestScrollPositions[subview][mode] = Math.max(0, Number(owner.scrollTop || 0));
  }
}

function restoreRequestScrollPosition() {
  const owner = activeRequestScrollOwner();
  if (!owner) {
    return;
  }
  const subview = normalizeRequestSubview(state.requestSubview);
  if (subview === "discover") {
    const expectedScrollTop = discoverHierarchyScrollPosition();
    const restoreToken = state.requestScrollRestoreToken + 1;
    state.requestScrollRestoreToken = restoreToken;
    state.requestScrollRestoring = true;
    owner.scrollTop = expectedScrollTop;
    window.requestAnimationFrame(() => {
      if (state.requestScrollRestoreToken !== restoreToken) return;
      if (activeRequestScrollOwner() !== owner) {
        state.requestScrollRestoring = false;
        return;
      }
      owner.scrollTop = expectedScrollTop;
      window.requestAnimationFrame(() => {
        if (state.requestScrollRestoreToken === restoreToken) {
          state.requestScrollRestoring = false;
        }
      });
    });
    return;
  }
  const mode = subview === "search"
    ? normalizeSearchMode(state.searchMode)
    : subview === "discover"
      ? normalizeDiscoverMode(state.discoverMode)
      : subview === "sources"
        ? normalizeSourcesMode(state.sourcesMode)
        : "";
  owner.scrollTop = Math.max(0, Number(state.requestScrollPositions?.[subview]?.[mode] || 0));
}

function requestSessionUserNoticePlacement() {
  const subview = normalizeRequestSubview(state.requestSubview);
  if (subview === "quick") {
    return elements.addForm ? { anchor: elements.addForm } : null;
  }
  if (subview === "search") {
    const mode = normalizeSearchMode(state.searchMode);
    const panel = elements.requestWorkspace?.querySelector(`[data-search-panel="${mode}"]`);
    const anchor = panel?.querySelector(".request-query-form");
    return anchor ? { anchor } : panel ? { container: panel } : null;
  }
  if (subview === "discover") {
    if (state.catalogAdvancedTool) {
      return elements.catalogAdvancedView ? { container: elements.catalogAdvancedView } : null;
    }
    const mode = normalizeDiscoverMode(state.discoverMode);
    const panel = elements.requestWorkspace?.querySelector(`[data-discover-panel="${mode}"]`);
    const form = panel?.querySelector("[data-category-browse-search], [data-d1-browse-search]");
    const anchor = form?.closest(".browse-search-bar") || form;
    return anchor ? { anchor } : panel ? { container: panel } : null;
  }
  if (subview === "sources") {
    const mode = normalizeSourcesMode(state.sourcesMode);
    const panel = elements.requestWorkspace?.querySelector(`[data-sources-panel="${mode}"]`);
    const anchor = panel?.querySelector(".source-action-row");
    return anchor ? { anchor } : panel ? { container: panel } : null;
  }
  return null;
}

function syncRequestSessionUserNoticePlacement() {
  const notice = elements.requestSessionUserNotice;
  const placement = requestSessionUserNoticePlacement();
  if (!notice || !placement) {
    return;
  }
  elements.requestWorkspace
    ?.querySelectorAll(".has-request-session-user-notice")
    .forEach((owner) => owner.classList.remove("has-request-session-user-notice"));
  if (placement.anchor) {
    if (notice.previousElementSibling !== placement.anchor) {
      placement.anchor.insertAdjacentElement("afterend", notice);
    }
  } else if (placement.container && placement.container.firstElementChild !== notice) {
    placement.container.prepend(notice);
  }
  if (!notice.hidden) {
    notice.parentElement?.classList.add("has-request-session-user-notice");
  }
}

function syncHostSearchCounts() {
  for (const mode of ["shared", "local"]) {
    const summary = document.querySelector(`[data-search-summary="${mode}"]`);
    if (!summary) continue;
    const search = state.searchModeState[mode];
    const data = search.pageData;
    summary.hidden = !state.developerMode || !data || Boolean(search.error);
    const known = Number.isSafeInteger(data?.matched_count) && data.matched_count >= 0;
    const total = known ? data.matched_count : search.items.length;
    const label = known ? "pagination.countTotal" : "pagination.countReturned";
    summary.textContent = t(label, {count: total});
    const container = mode === "shared" ? elements.sharedSearchResults : elements.searchResults;
    const record = androidBrowsePages.get(container);
    if (record && !record.frame.hidden) record.pager.update(androidBrowseOptions(container, search.items, t("search.empty")));
  }
}

function syncSearchModeSelection() {
  syncHostSearchCounts();
  const activeMode = normalizeSearchMode(state.searchMode);
  const focusedMode = normalizeSearchMode(state.focusedSearchMode, activeMode);
  state.searchMode = activeMode;
  state.focusedSearchMode = focusedMode;
  elements.searchModeButtons?.forEach((button) => {
    const mode = normalizeSearchMode(button.dataset.searchMode, "");
    button.setAttribute("aria-selected", String(mode === activeMode));
    button.tabIndex = mode === focusedMode ? 0 : -1;
  });
  elements.searchModePanels?.forEach((panel) => {
    setRequestPanelVisibility(panel, panel.dataset.searchPanel === activeMode);
  });
  window.BilikaraBrowseSearch?.primary(elements.searchForm, {translate:t});
  window.BilikaraBrowseSearch?.primary(elements.sharedSearchForm, {translate:t});
  syncRequestSessionUserNoticePlacement();
}

function syncDiscoverModeSelection() {
  const activeMode = normalizeDiscoverMode(state.discoverMode);
  const focusedMode = normalizeDiscoverMode(state.focusedDiscoverMode, activeMode);
  const advancedOpen = Boolean(state.catalogAdvancedTool);
  state.discoverMode = activeMode;
  state.focusedDiscoverMode = focusedMode;
  elements.discoverModeButtons?.forEach((button) => {
    const mode = normalizeDiscoverMode(button.dataset.discoverMode, "");
    button.setAttribute("aria-selected", String(mode === activeMode && !advancedOpen));
    button.tabIndex = mode === focusedMode ? 0 : -1;
  });
  elements.discoverModePanels?.forEach((panel) => {
    setRequestPanelVisibility(
      panel,
      !advancedOpen && panel.dataset.discoverPanel === activeMode,
    );
  });
  setRequestPanelVisibility(elements.catalogAdvancedView, advancedOpen);
  elements.catalogAdvancedView?.classList.toggle("has-catalog-tool", advancedOpen);
  elements.requestWorkspace?.classList.toggle("has-catalog-tool", advancedOpen);
  elements.hostWorkspaceRegion?.classList.toggle("has-catalog-tool", advancedOpen);
  if (!advancedOpen) {
    if (activeMode === "categories") {
      renderCategoryBrowseView();
    } else {
      restoreD1BrowseMode(activeMode);
      renderD1BrowseView();
    }
  }
  syncRequestSessionUserNoticePlacement();
}

function syncSourcesModeSelection() {
  const activeMode = normalizeSourcesMode(state.sourcesMode);
  const focusedMode = normalizeSourcesMode(state.focusedSourcesMode, activeMode);
  state.sourcesMode = activeMode;
  state.focusedSourcesMode = focusedMode;
  elements.sourcesModeButtons?.forEach((button) => {
    const mode = normalizeSourcesMode(button.dataset.sourcesMode, "");
    button.setAttribute("aria-selected", String(mode === activeMode));
    button.tabIndex = mode === focusedMode ? 0 : -1;
  });
  elements.sourcesModePanels?.forEach((panel) => {
    setRequestPanelVisibility(panel, panel.dataset.sourcesPanel === activeMode);
  });
  if (activeMode === "uids") {
    renderFollowBrowse();
  } else if (activeMode === "favorites") {
    renderFavlistBrowse();
  }
  syncRequestSessionUserNoticePlacement();
}

function ensureActiveSourcesLoaded() {
  const activeMode = normalizeSourcesMode(state.sourcesMode);
  if (activeMode === "uids" && !state.followBrowseData && !state.followBrowseLoading) {
    void loadFollowBrowse({ uid: "", query: state.followBrowseQuery });
  } else if (activeMode === "favorites" && !state.favlistBrowseData && !state.favlistBrowseLoading) {
    void loadFavlistBrowse({ folderId: "", query: state.favlistBrowseQuery });
  }
}

function syncRequestSubviewSelection() {
  const activeSubview = normalizeRequestSubview(state.requestSubview);
  const focusedSubview = normalizeRequestSubview(state.focusedRequestSubview, activeSubview);
  state.requestSubview = activeSubview;
  state.focusedRequestSubview = focusedSubview;
  if (elements.requestWorkspace) {
    elements.requestWorkspace.dataset.requestSubview = activeSubview;
  }
  if (elements.appShell) {
    elements.appShell.dataset.requestSubview = activeSubview;
  }
  elements.requestSubviewButtons?.forEach((button) => {
    const subview = normalizeRequestSubview(button.dataset.requestView, "");
    button.setAttribute("aria-selected", String(subview === activeSubview));
    button.tabIndex = subview === focusedSubview ? 0 : -1;
  });
  elements.requestSubviewPanels?.forEach((panel) => {
    setRequestPanelVisibility(panel, panel.dataset.requestPanel === activeSubview);
  });
  if (activeSubview === "search") {
    syncSearchModeSelection();
  } else if (activeSubview === "discover") {
    syncDiscoverModeSelection();
  } else if (activeSubview === "sources") {
    syncSourcesModeSelection();
  }
  syncRequestSessionUserNoticePlacement();
  globalThis.BilikaraHostLayout?.syncRequestTabs?.();
}

function closeRequestDetailForNavigation() {
  if (!searchDetailController?.isOpen?.()) {
    return false;
  }
  const activeKey = state.activeRequestDetailOriginKey;
  const selected = activeKey ? state.requestDetailSelections?.[activeKey] : null;
  if (selected) {
    selected.closedForNavigation = true;
  }
  searchDetailController.close({ immediate: true, restoreFocus: false, reason: "navigation" });
  state.activeRequestDetailOriginKey = "";
  return true;
}

function activateRequestSubview(subview, { focusTab = false, rememberScroll = true } = {}) {
  const nextSubview = normalizeRequestSubview(subview, "");
  if (!nextSubview) {
    return false;
  }
  if (rememberScroll) rememberRequestScrollPosition();
  const changed = state.requestSubview !== nextSubview;
  if (changed) leaveSourceEditors();
  if (changed) {
    closeRequestDetailForNavigation();
  }
  state.requestSubview = nextSubview;
  state.focusedRequestSubview = nextSubview;
  syncRequestSubviewSelection();
  if (nextSubview === "sources") {
    ensureActiveSourcesLoaded();
  }
  restoreRequestScrollPosition();
  if (focusTab) {
    Array.from(elements.requestSubviewButtons || [])
      .find((button) => button.dataset.requestView === nextSubview)
      ?.focus({ preventScroll: true });
  }
  globalThis.BilikaraHostLayout?.rememberSubTabs?.();
  return changed;
}

function activateSearchMode(mode, { focusTab = false } = {}) {
  const nextMode = normalizeSearchMode(mode, "");
  if (!nextMode) {
    return false;
  }
  rememberRequestScrollPosition();
  const changed = state.searchMode !== nextMode;
  if (changed) {
    closeRequestDetailForNavigation();
  }
  state.searchMode = nextMode;
  state.focusedSearchMode = nextMode;
  syncSearchModeSelection();
  restoreRequestScrollPosition();
  if (focusTab) {
    Array.from(elements.searchModeButtons || [])
      .find((button) => button.dataset.searchMode === nextMode)
      ?.focus({ preventScroll: true });
  }
  globalThis.BilikaraHostLayout?.rememberSubTabs?.();
  return changed;
}

function activateDiscoverMode(mode, { focusTab = false } = {}) {
  const nextMode = normalizeDiscoverMode(mode, "");
  if (!nextMode) {
    return false;
  }
  rememberRequestScrollPosition();
  if (["name", "artist"].includes(state.discoverMode)) {
    rememberD1BrowseMode(state.discoverMode);
  }
  const changed = state.discoverMode !== nextMode || Boolean(state.catalogAdvancedTool);
  if (changed) {
    closeRequestDetailForNavigation();
  }
  state.catalogAdvancedTool = "";
  state.discoverMode = nextMode;
  state.focusedDiscoverMode = nextMode;
  syncDiscoverModeSelection();
  restoreRequestScrollPosition();
  if (focusTab) {
    Array.from(elements.discoverModeButtons || [])
      .find((button) => button.dataset.discoverMode === nextMode)
      ?.focus({ preventScroll: true });
  }
  globalThis.BilikaraHostLayout?.rememberSubTabs?.();
  return changed;
}

function activateSourcesMode(mode, { focusTab = false } = {}) {
  const nextMode = normalizeSourcesMode(mode, "");
  if (!nextMode) {
    return false;
  }
  rememberRequestScrollPosition();
  const changed = state.sourcesMode !== nextMode;
  if (changed) leaveSourceEditors();
  if (changed) {
    closeRequestDetailForNavigation();
  }
  state.sourcesMode = nextMode;
  state.focusedSourcesMode = nextMode;
  syncSourcesModeSelection();
  ensureActiveSourcesLoaded();
  restoreRequestScrollPosition();
  if (focusTab) {
    Array.from(elements.sourcesModeButtons || [])
      .find((button) => button.dataset.sourcesMode === nextMode)
      ?.focus({ preventScroll: true });
  }
  globalThis.BilikaraHostLayout?.rememberSubTabs?.();
  return changed;
}

function handleHorizontalTabKeydown(event, values, activate) {
  const currentValue = String(
    event.currentTarget?.dataset?.requestView
      || event.currentTarget?.dataset?.searchMode
      || event.currentTarget?.dataset?.discoverMode
      || event.currentTarget?.dataset?.sourcesMode
      || "",
  );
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

function renderHostWorkspaceSelection({ measureNarrowLayout = true } = {}) {
  const previousNarrowToolLayout = elements.appShell?.dataset.narrowToolLayout || "";
  const nextNarrowToolLayout = measureNarrowLayout || !previousNarrowToolLayout
    ? syncNarrowToolLayout()
    : previousNarrowToolLayout;
  const activeWorkspace = normalizeHostWorkspaceName(state.activeHostWorkspace, "queue");
  const focusedWorkspace = normalizeHostWorkspaceName(
    state.focusedHostWorkspace,
    activeWorkspace,
  );
  const requestOverlay = activeWorkspace === "request"
    && state.hostWorkspaceOverlayOpen
    && hostRequestWorkspaceUsesOverlay();
  const requestOverlayClosed = activeWorkspace === "request"
    && !state.hostWorkspaceOverlayOpen
    && hostRequestWorkspaceUsesOverlay();
  const narrowToolSheet = hostNarrowToolSheetUsesOverlay();
  if (narrowToolSheet && !state.hostNarrowToolSheetActive) {
    // A temporary two-column layout must not erase an explicitly opened drawer.
    // Fresh idle layouts still fold; an active focus owner also keeps it open.
    state.hostWorkspaceOverlayOpen = state.hostWorkspaceOverlayRestoreOpen
      || typeof document !== "undefined"
        && Boolean(elements.hostWorkspaceRegion?.contains?.(document.activeElement)
          || state.sessionUserEditor?.editor?.node.contains(document.activeElement));
    state.hostWorkspaceOverlayRestoreOpen = false;
  } else if (!narrowToolSheet) {
    if (state.hostNarrowToolSheetActive) {
      state.hostWorkspaceOverlayRestoreOpen = state.hostWorkspaceOverlayOpen;
    }
    state.hostWorkspaceOverlayOpen = false;
  }
  state.hostNarrowToolSheetActive = narrowToolSheet;
  const narrowToolSheetClosed = narrowToolSheet && !state.hostWorkspaceOverlayOpen;
  if (activeWorkspace !== "users" || narrowToolSheetClosed) {
    state.sessionUserEditor?.closeEditor({ restoreFocus: false });
  }
  const workspaceTransition = state.hostWorkspaceTransition?.to === activeWorkspace
    ? state.hostWorkspaceTransition
    : null;

  state.activeHostWorkspace = activeWorkspace;
  state.focusedHostWorkspace = focusedWorkspace;
  if (elements.appShell) {
    elements.appShell.dataset.activeWorkspace = activeWorkspace;
    elements.appShell.classList.toggle("host-workspace-overlay-open", requestOverlay);
    elements.appShell.classList.toggle("host-tool-sheet-open", narrowToolSheet && !narrowToolSheetClosed);
    elements.appShell.classList.toggle("host-tool-sheet-closed", narrowToolSheetClosed);
  }
  if (elements.hostWorkspaceRegion) {
    elements.hostWorkspaceRegion.dataset.activeWorkspace = activeWorkspace;
    if (workspaceTransition) {
      elements.hostWorkspaceRegion.dataset.toolTransitionDirection = workspaceTransition.direction;
    } else {
      delete elements.hostWorkspaceRegion.dataset.toolTransitionDirection;
    }
    elements.hostWorkspaceRegion.setAttribute(
      "aria-labelledby",
      `work-rail-${activeWorkspace}`,
    );
    elements.hostWorkspaceRegion.inert = narrowToolSheetClosed;
    elements.hostWorkspaceRegion.setAttribute("aria-hidden", String(narrowToolSheetClosed));
  }
  const sessionUsersAvailable = Array.isArray(state.data?.session_users)
    && state.data.session_users.length > 0;
  elements.hostWorkspaceButtons?.forEach((button) => {
    const workspace = normalizeHostWorkspaceName(button.dataset.hostWorkspace, "");
    const selected = workspace === activeWorkspace;
    button.setAttribute("aria-selected", String(selected));
    if (narrowToolSheet) {
      button.setAttribute("aria-expanded", String(selected && !narrowToolSheetClosed));
    } else {
      button.removeAttribute?.("aria-expanded");
    }
    button.tabIndex = workspace === focusedWorkspace ? 0 : -1;
    button.classList.toggle("needs-attention", workspace === "users" && !sessionUsersAvailable);
  });
  elements.hostWorkspacePanels?.forEach((panel) => {
    const workspace = normalizeHostWorkspaceName(panel.dataset.hostWorkspacePanel, "");
    const transitionRole = workspaceTransition?.resume && workspace === workspaceTransition.to
      ? "resume"
      : (workspaceTransition && workspace === workspaceTransition.from
        ? "out"
        : (workspaceTransition && workspace === workspaceTransition.to ? "in" : ""));
    const visible = workspace === activeWorkspace
      && ((workspace === "request" && Boolean(state.requestWorkspaceExpansion))
        || (!requestOverlayClosed && !narrowToolSheetClosed));
    panel.hidden = !visible;
    panel.inert = !visible || transitionRole === "out";
    panel.setAttribute("aria-hidden", String(!visible));
    panel.classList.toggle("is-tool-transition-in", transitionRole === "in");
    panel.classList.toggle("is-tool-transition-out", transitionRole === "out");
    panel.classList.toggle("is-tool-transition-resume", transitionRole === "resume");
    applyHostWorkspaceTransitionVisual(panel, workspaceTransition, transitionRole);
  });
  if (elements.hostWorkspaceBackdrop) {
    elements.hostWorkspaceBackdrop.hidden = !requestOverlay;
    elements.hostWorkspaceBackdrop.inert = !requestOverlay;
    elements.hostWorkspaceBackdrop.setAttribute("aria-hidden", String(!requestOverlay));
  }
  if (typeof scheduleQueueScrollOwnershipSync === "function") {
    scheduleQueueScrollOwnershipSync();
  }
  globalThis.BilikaraHostLayout?.syncVisibility();
  globalThis.syncContributorSettings?.(activeWorkspace === "settings" && !narrowToolSheetClosed);
  if (
    previousNarrowToolLayout
    && previousNarrowToolLayout !== nextNarrowToolLayout
    && typeof window.requestAnimationFrame === "function"
  ) {
    // WebKit can report the pre-collapse Stage height for the first resize
    // frame. Measure again after the resident/overlay grid has painted so the
    // playback controls can reclaim space released by the tool workspace.
    window.requestAnimationFrame(() => {
      window.requestAnimationFrame(schedulePersistentStageMeasurement);
    });
  }
}

function normalizeHostWorkspaceName(value, fallback = "queue") {
  const candidate = String(value || "").trim().toLowerCase();
  return ["queue", "history", "request", "random", "users", "settings"].includes(candidate)
    ? candidate
    : fallback;
}

const hostWorkspaceRailOrder = Object.freeze([
  "queue",
  "history",
  "request",
  "random",
  "users",
  "settings",
]);

const hostWorkspaceContentTransitionMs = 190;
const hostWorkspaceResumeTransitionMs = 120;

function hostWorkspaceReducedMotion() {
  return typeof window !== "undefined" && Boolean(
    window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches,
  );
}

function hostWorkspaceContentVisual(panel) {
  const content = panel?.firstElementChild || panel;
  if (!content || typeof getComputedStyle !== "function") {
    return { opacity: 1 };
  }
  const style = getComputedStyle(content);
  const opacity = Math.max(0, Math.min(1, Number.parseFloat(style.opacity) || 0));
  return { opacity };
}

function currentHostWorkspaceVisualSource(fallbackWorkspace) {
  const fallback = normalizeHostWorkspaceName(fallbackWorkspace, "queue");
  const candidates = Array.from(elements.hostWorkspacePanels || [])
    .filter((panel) => {
      if (!panel.hidden) {
        return true;
      }
      return panel.classList.contains("is-tool-transition-out")
        || panel.classList.contains("is-tool-transition-in")
        || panel.classList.contains("is-tool-transition-resume");
    })
    .map((panel) => ({
      workspace: normalizeHostWorkspaceName(panel.dataset.hostWorkspacePanel, ""),
      ...hostWorkspaceContentVisual(panel),
      geometry: (() => {
        const box = panel.getBoundingClientRect();
        const region = elements.hostWorkspaceRegion.getBoundingClientRect();
        return { display: getComputedStyle(panel).display, width: box.width, height: box.height,
          left: box.left - region.left - elements.hostWorkspaceRegion.clientLeft,
          top: box.top - region.top - elements.hostWorkspaceRegion.clientTop };
      })(),
    }))
    .filter((candidate) => candidate.workspace);
  candidates.sort((left, right) => right.opacity - left.opacity);
  return candidates[0] || {
    workspace: fallback,
    opacity: 1,
  };
}

function applyHostWorkspaceTransitionVisual(panel, transition, role) {
  panel.style?.removeProperty?.("--host-tool-start-opacity");
  for (const key of ["display", "width", "height", "left", "top"]) {
    panel.style?.removeProperty?.(`--host-tool-exit-${key}`);
  }
  if (!transition || !role) {
    return;
  }
  if (role === "out") {
    panel.style?.setProperty?.("--host-tool-start-opacity", String(transition.outgoingOpacity ?? 1));
    const geometry = transition.outgoingGeometry;
    if (geometry) {
      // Leaving content keeps its grid/flex layout and border-box size. Only
      // opacity changes; switching the next workspace must not reflow it.
      for (const key of ["display", "width", "height", "left", "top"]) {
        const value = key === "top" ? geometry.top + elements.hostWorkspaceRegion.scrollTop : geometry[key];
        panel.style.setProperty(`--host-tool-exit-${key}`, key === "display" ? value : `${value}px`);
      }
    }
  } else if (role === "resume") {
    panel.style?.setProperty?.("--host-tool-start-opacity", String(transition.incomingOpacity ?? 0));
  }
}

function restartHostWorkspaceTransitionAnimations() {
  let cleared = false;
  elements.hostWorkspacePanels?.forEach((panel) => {
    if (
      panel.classList.contains("is-tool-transition-in")
      || panel.classList.contains("is-tool-transition-out")
      || panel.classList.contains("is-tool-transition-resume")
    ) {
      cleared = true;
    }
    panel.classList.remove?.(
      "is-tool-transition-in",
      "is-tool-transition-out",
      "is-tool-transition-resume",
    );
  });
  if (cleared) {
    elements.hostWorkspaceRegion?.getBoundingClientRect?.();
  }
}

function beginHostWorkspaceTransition(fromWorkspace, toWorkspace) {
  const from = normalizeHostWorkspaceName(fromWorkspace, "");
  const to = normalizeHostWorkspaceName(toWorkspace, "");
  const fromIndex = hostWorkspaceRailOrder.indexOf(from);
  const toIndex = hostWorkspaceRailOrder.indexOf(to);
  const reducedMotion = hostWorkspaceReducedMotion();
  if (!from || !to || from === to || fromIndex < 0 || toIndex < 0 || reducedMotion) {
    if (state.hostWorkspaceTransitionTimer) {
      globalThis.clearTimeout(state.hostWorkspaceTransitionTimer);
      state.hostWorkspaceTransitionTimer = null;
    }
    state.hostWorkspaceTransition = null;
    return null;
  }
  if (state.hostWorkspaceTransitionTimer) {
    globalThis.clearTimeout(state.hostWorkspaceTransitionTimer);
  }
  const visualSource = currentHostWorkspaceVisualSource(from);
  restartHostWorkspaceTransitionAnimations();
  const resume = visualSource.workspace === to;
  const transition = {
    from: resume ? "" : visualSource.workspace,
    to,
    direction: toIndex > fromIndex ? "forward" : "backward",
    resume,
    outgoingOpacity: visualSource.opacity,
    outgoingGeometry: visualSource.geometry,
    incomingOpacity: resume ? visualSource.opacity : 0,
    token: Number(state.hostWorkspaceTransition?.token || 0) + 1,
  };
  state.hostWorkspaceTransition = transition;
  state.hostWorkspaceTransitionTimer = globalThis.setTimeout(() => {
    if (state.hostWorkspaceTransition?.token !== transition.token) {
      return;
    }
    state.hostWorkspaceTransition = null;
    state.hostWorkspaceTransitionTimer = null;
    renderHostWorkspaceSelection({ measureNarrowLayout: false });
  }, resume ? hostWorkspaceResumeTransitionMs : hostWorkspaceContentTransitionMs);
  return transition;
}

function hostRequestWorkspaceUsesOverlay() {
  return false;
}

function openExpandedRequestWorkspace() {
  if (!state.developerMode || state.requestWorkspaceExpansion || !elements.requestWorkspaceModalCard) return;
  const panel = elements.requestWorkspace;
  const anchor = document.createComment("request workspace position");
  const scroll = [...panel.querySelectorAll("*")].filter(node => node.scrollTop || node.scrollLeft)
    .map(node => [node, node.scrollTop, node.scrollLeft]);
  panel.before(anchor);
  state.requestWorkspaceExpansion = { anchor, opener: document.activeElement, shellInert: elements.appShell.inert };
  const tabs = document.querySelector(".request-subview-tabs");
  if (tabs && !panel.contains(tabs)) {
    const tabsAnchor = document.createComment("compact request tabs position");
    tabs.before(tabsAnchor);
    state.requestWorkspaceExpansion.tabs = { node: tabs, anchor: tabsAnchor };
    panel.querySelector(".request-workspace-navigation").insertBefore(tabs, elements.requestWorkspaceExpand.parentElement);
  }
  // Move the existing forms, never clone them or touch the media tree.
  elements.requestWorkspaceModalCard.append(panel);
  elements.requestWorkspaceModal.classList.remove("hidden");
  elements.requestWorkspaceExpand.hidden = true;
  elements.requestWorkspaceCollapse.hidden = false;
  elements.appShell.inert = true;
  panel.setAttribute("role", "region");
  panel.setAttribute("aria-labelledby", "workspace-request-heading");
  scroll.forEach(([node, top, left]) => { node.scrollTop = top; node.scrollLeft = left; });
  elements.requestWorkspaceCollapse.focus({ preventScroll: true });
}

function closeExpandedRequestWorkspace({ restoreFocus = true } = {}) {
  const expansion = state.requestWorkspaceExpansion;
  if (!expansion) return false;
  const panel = elements.requestWorkspace;
  const scroll = [...panel.querySelectorAll("*")].filter(node => node.scrollTop || node.scrollLeft)
    .map(node => [node, node.scrollTop, node.scrollLeft]);
  expansion.anchor.replaceWith(panel);
  expansion.tabs?.anchor.replaceWith(expansion.tabs.node);
  elements.requestWorkspaceModal.classList.add("hidden");
  elements.requestWorkspaceExpand.hidden = false;
  elements.requestWorkspaceCollapse.hidden = true;
  elements.appShell.inert = expansion.shellInert;
  panel.setAttribute("role", "tabpanel");
  panel.setAttribute("aria-labelledby", "work-rail-request");
  state.requestWorkspaceExpansion = null;
  renderHostWorkspaceSelection();
  scroll.forEach(([node, top, left]) => { node.scrollTop = top; node.scrollLeft = left; });
  if (restoreFocus && expansion.opener?.isConnected) expansion.opener.focus({ preventScroll: true });
  return true;
}

function trapDeveloperDialogFocus(event, dialog) {
  if (event.key !== "Tab") return;
  const controls = [...dialog.querySelectorAll('button, a[href], input, select, textarea, [tabindex]')]
    .filter(node => !node.disabled && node.tabIndex >= 0 && !node.closest("[inert]") && node.getClientRects().length);
  const first = controls[0], last = controls[controls.length - 1];
  if (!first) return;
  if (event.shiftKey && (document.activeElement === first || !dialog.contains(document.activeElement))) {
    event.preventDefault(); last.focus({ preventScroll: true });
  } else if (!event.shiftKey && (document.activeElement === last || !dialog.contains(document.activeElement))) {
    event.preventDefault(); first.focus({ preventScroll: true });
  }
}

function hostTwoColumnsFit(bounds, { includeDesktopChrome = false } = {}) {
  if (!bounds || typeof window.getComputedStyle !== "function") return false;
  const style = window.getComputedStyle(elements.appShell);
  const rem = parseFloat(window.getComputedStyle(document.documentElement).fontSize) || 16;
  const length = name => parseFloat(style.getPropertyValue(name)) || 0;
  const gap = length("--host-shell-gap") || 12;
  // Android measures the desktop shell's available space even while the phone
  // dock is visible. The phone layout must not change its own admission input.
  const inlineChrome = includeDesktopChrome
    ? 2 * length("--host-shell-padding-inline") + length("--host-rail-width") + gap : 0;
  const blockChrome = includeDesktopChrome
    ? length("--host-shell-header-height") + length("--host-shell-header-gap") + length("--host-shell-padding-bottom") : 0;
  return bounds.width - inlineChrome >= (length("--host-stage-min-rem") + length("--host-workspace-min-rem")) * rem + gap
    && bounds.height - blockChrome >= length("--host-two-column-min-block-rem") * rem;
}

function syncHostColumnAdmission() {
  const root = document.documentElement;
  if (state.stageLayoutFrozen) return root.dataset.hostColumns || "compact";
  const recording = state.performanceRecording;
  if (recording) recording.counts.columns++;
  if (globalThis.BilikaraHostLayout?.isPortrait()) {
    if (recording && root.dataset.hostColumns !== "phone") recording.counts.columns_changes++;
    root.dataset.hostColumns = "phone";
    return "phone";
  }
  const bounds = elements.hostContentRegion?.getBoundingClientRect?.();
  if (!bounds || typeof window.getComputedStyle !== "function") return "compact";
  // Android admits the landscape shell only when it has room for two columns.
  const androidLandscape = root.dataset.hostPlatform === "android" && globalThis.BilikaraHostLayout;
  const layout = androidLandscape || hostTwoColumnsFit(bounds) ? "two" : "compact";
  if (root.dataset.hostColumns !== layout) {
    root.dataset.hostColumns = layout;
    if (recording) recording.counts.columns_changes++;
  }
  return layout;
}

function narrowHostViewport() {
  return syncHostColumnAdmission() === "compact";
}

function syncNarrowToolLayout() {
  if (!elements.appShell) {
    return "wide";
  }
  if (globalThis.BilikaraHostLayout?.isPortrait()) {
    elements.appShell.dataset.narrowToolLayout = "portrait";
    elements.appShell.style?.removeProperty?.("--narrow-stage-resident-height");
    return "portrait";
  }
  if (!narrowHostViewport()) {
    elements.appShell.dataset.narrowToolLayout = "wide";
    elements.appShell.style?.removeProperty?.("--narrow-stage-resident-height");
    return "wide";
  }
  const contentRect = elements.hostContentRegion?.getBoundingClientRect?.();
  const canReadComputedStyle = typeof window.getComputedStyle === "function";
  const panelStyle = elements.playerPanel && canReadComputedStyle
    ? window.getComputedStyle(elements.playerPanel)
    : null;
  const contentWidth = Math.max(0, Number(contentRect?.width || 0));
  const contentHeight = Math.max(0, Number(contentRect?.height || 0));
  const panelPaddingInline = (parseFloat(panelStyle?.paddingLeft) || 0)
    + (parseFloat(panelStyle?.paddingRight) || 0);
  const panelPaddingBlock = (parseFloat(panelStyle?.paddingTop) || 0)
    + (parseFloat(panelStyle?.paddingBottom) || 0);
  const panelGap = parseFloat(panelStyle?.rowGap || panelStyle?.gap) || 10;
  const headerHeight = elements.playerPanel
    ?.querySelector(".panel-head")
    ?.getBoundingClientRect?.().height || 42;
  const variantHeight = elements.audioVariantAnchor && !elements.audioVariantAnchor.hidden
    ? elements.audioVariantAnchor.getBoundingClientRect?.().height || 0
    : 0;
  const presentationActive = ["purek","native"].includes(state.data?.media_output?.target) || (typeof presentationCompositionActive === "function"
    ? presentationCompositionActive()
    : false);
  // The transport row also shows for native local engines; a hidden or
  // undisplayed row measures zero.
  const presentationControlsHeight = elements.presentationHostControls
    && !elements.presentationHostControls.hidden
    ? elements.presentationHostControls.getBoundingClientRect?.().height || 0
    : 0;
  const toggleHeight = elements.stageControlsToggle?.getBoundingClientRect?.().height || 40;
  const frameWidth = Math.max(0, contentWidth - panelPaddingInline);
  const frameHeight = frameWidth * (9 / 16);
  const persistentRowGapCount = (variantHeight > 0 ? 3 : 2)
    + (presentationControlsHeight > 0 ? 1 : 0);
  const compactStageHeight = Math.ceil(
    panelPaddingBlock + headerHeight + variantHeight + presentationControlsHeight
      + toggleHeight + frameHeight
      + (panelGap * persistentRowGapCount),
  );
  const shellGap = canReadComputedStyle
    ? parseFloat(
      window.getComputedStyle(elements.appShell).getPropertyValue("--host-shell-gap"),
    ) || 12
    : 12;
  const minimumResidentToolHeight = 300;
  const availableStageHeight = Math.floor(
    contentHeight - minimumResidentToolHeight - shellGap,
  );
  const inlineFit = findStageControlFit(frameWidth, { layout: "inline" });
  const inlineTraySize = inlineFit.size;
  const inlineTrayHeight = inlineTraySize.height;
  const inlineTrayFitsWidth = inlineTraySize.width <= frameWidth + 1
    && inlineTraySize.contentFits;
  const fullStageHeight = Math.ceil(
    panelPaddingBlock + headerHeight + variantHeight + presentationControlsHeight
      + frameHeight + inlineTrayHeight
      + (panelGap * persistentRowGapCount),
  );

  if (presentationActive) {
    const minimumFrameHeight = Math.min(
      frameHeight,
      Math.max(180, Math.min(260, frameHeight)),
    );
    const minimumInlineStageHeight = Math.ceil(
      panelPaddingBlock + headerHeight + variantHeight + presentationControlsHeight
        + minimumFrameHeight + inlineTrayHeight
        + (panelGap * persistentRowGapCount),
    );
    const resident = contentWidth > 0
      && contentHeight > 0
      && inlineTrayFitsWidth
      && availableStageHeight >= minimumInlineStageHeight;
    if (!resident) {
      elements.appShell.dataset.narrowToolLayout = "overlay";
      elements.appShell.style?.removeProperty?.("--narrow-stage-resident-height");
      return "overlay";
    }
    elements.appShell.dataset.narrowToolLayout = "resident";
    elements.appShell.style?.setProperty?.(
      "--narrow-stage-resident-height",
      `${Math.max(
        minimumInlineStageHeight,
        Math.min(fullStageHeight, availableStageHeight),
      )}px`,
    );
    return "resident";
  }

  const resident = contentWidth > 0
    && contentHeight > 0
    && availableStageHeight >= compactStageHeight;
  if (!resident) {
    elements.appShell.dataset.narrowToolLayout = "overlay";
    elements.appShell.style?.removeProperty?.("--narrow-stage-resident-height");
    return "overlay";
  }
  const residentStageHeight = inlineTrayFitsWidth && availableStageHeight >= fullStageHeight
    ? fullStageHeight
    : compactStageHeight;
  elements.appShell.dataset.narrowToolLayout = "resident";
  elements.appShell.style?.setProperty?.(
    "--narrow-stage-resident-height",
    `${Math.max(1, Math.floor(residentStageHeight))}px`,
  );
  return "resident";
}

function hostNarrowToolSheetUsesOverlay() {
  if (globalThis.BilikaraHostLayout?.isPortrait()) return false;
  return narrowHostViewport()
    && elements.appShell?.dataset.narrowToolLayout !== "resident";
}

function hostWorkspaceButton(workspace) {
  const normalized = normalizeHostWorkspaceName(workspace, "");
  return Array.from(elements.hostWorkspaceButtons || []).find(
    (button) => button.dataset.hostWorkspace === normalized,
  ) || null;
}

function rememberHostWorkspaceScrollPosition(workspace = state.activeHostWorkspace) {
  const normalized = normalizeHostWorkspaceName(workspace, "");
  if (!normalized || !elements.hostWorkspaceRegion) {
    return;
  }
  if (!state.hostWorkspaceScrollPositions) state.hostWorkspaceScrollPositions = {};
  state.hostWorkspaceScrollPositions[normalized] = Math.max(
    0,
    Number(elements.hostWorkspaceRegion.scrollTop || 0),
  );
}

function restoreHostWorkspaceScrollPosition(workspace = state.activeHostWorkspace) {
  const normalized = normalizeHostWorkspaceName(workspace, "");
  if (!normalized || !elements.hostWorkspaceRegion) {
    return;
  }
  const scrollTop = Math.max(
    0,
    Number(state.hostWorkspaceScrollPositions?.[normalized] || 0),
  );
  elements.hostWorkspaceRegion.scrollTop = scrollTop;
  const transition = state.hostWorkspaceTransition;
  if (transition?.outgoingGeometry) {
    const panel = [...elements.hostWorkspacePanels].find(node => node.dataset.hostWorkspacePanel === transition.from);
    panel?.style.setProperty("--host-tool-exit-top", `${transition.outgoingGeometry.top + elements.hostWorkspaceRegion.scrollTop}px`);
  }
}

function activateHostWorkspace(workspace, { inputOrigin = "pointer" } = {}) {
  const nextWorkspace = normalizeHostWorkspaceName(workspace, "");
  if (!nextWorkspace) {
    return false;
  }
  if (nextWorkspace !== "request") closeExpandedRequestWorkspace({ restoreFocus: false });
  rememberHostWorkspaceScrollPosition();
  if (state.activeHostWorkspace === "request" && typeof rememberRequestScrollPosition === "function") {
    rememberRequestScrollPosition();
  }
  const changed = state.activeHostWorkspace !== nextWorkspace;
  if (changed) {
    leaveSourceEditors();
    state.sessionUserEditor?.setMode("");
  }
  const interactiveActivation = inputOrigin === "pointer" || inputOrigin === "keyboard";
  if (changed && interactiveActivation) {
    beginHostWorkspaceTransition(state.activeHostWorkspace, nextWorkspace);
  } else if (changed) {
    state.hostWorkspaceTransition = null;
    if (state.hostWorkspaceTransitionTimer) {
      window.clearTimeout(state.hostWorkspaceTransitionTimer);
      state.hostWorkspaceTransitionTimer = null;
    }
  }
  const previousToolSheetOpen = state.hostWorkspaceOverlayOpen;
  if (changed) {
    if (typeof closeOpenMenus === "function") {
      closeOpenMenus({ restoreFocus: false });
    }
    if (typeof closeRequestDetailForNavigation === "function") {
      closeRequestDetailForNavigation();
    } else if (typeof searchDetailController !== "undefined") {
      searchDetailController?.close({ immediate: true });
    }
  }
  state.activeHostWorkspace = nextWorkspace;
  state.focusedHostWorkspace = nextWorkspace;
  if (hostNarrowToolSheetUsesOverlay()) {
    state.hostWorkspaceOverlayOpen = !changed && interactiveActivation
      ? !state.hostWorkspaceOverlayOpen
      : true;
  } else {
    state.hostWorkspaceOverlayOpen = false;
  }
  renderHostWorkspaceSelection({ measureNarrowLayout: false });
  if (nextWorkspace === "request" && typeof syncRequestSubviewSelection === "function") {
    syncRequestSubviewSelection();
    if (typeof restoreRequestScrollPosition === "function") {
      restoreRequestScrollPosition();
    }
  }
  if (nextWorkspace === "history") {
    loadPlayedSessions().catch((error) => {
      console.warn("加载历史场次失败:", error);
    });
  }
  if (nextWorkspace === "settings") void refreshAndroidDiagnosticsSupport();
  restoreHostWorkspaceScrollPosition(nextWorkspace);
  globalThis.BilikaraHostLayout?.workspaceActivated(nextWorkspace, inputOrigin);

  const trigger = hostWorkspaceButton(nextWorkspace);
  if (inputOrigin === "pointer") {
    trigger?.focus({ preventScroll: true });
  } else if (inputOrigin === "keyboard") {
    const heading = Array.from(elements.hostWorkspacePanels || [])
      .find((panel) => (
        panel.dataset.hostWorkspacePanel === nextWorkspace && !panel.hidden
      ))
      ?.querySelector("[data-host-workspace-heading]");
    heading?.focus({ preventScroll: true });
  }
  return changed || previousToolSheetOpen !== state.hostWorkspaceOverlayOpen;
}

function focusHostWorkspaceRailItem(workspace) {
  const nextWorkspace = normalizeHostWorkspaceName(workspace, "");
  const trigger = hostWorkspaceButton(nextWorkspace);
  if (!nextWorkspace || !trigger) {
    return false;
  }
  state.focusedHostWorkspace = nextWorkspace;
  elements.hostWorkspaceButtons?.forEach((button) => {
    button.tabIndex = button === trigger ? 0 : -1;
  });
  trigger.focus({ preventScroll: true });
  return true;
}

function handleHostWorkspaceRailKeydown(event) {
  const currentWorkspace = normalizeHostWorkspaceName(
    event.currentTarget?.dataset?.hostWorkspace,
    state.focusedHostWorkspace,
  );
  const workspaces = hostWorkspaceRailOrder;
  const currentIndex = Math.max(0, workspaces.indexOf(currentWorkspace));
  let targetIndex = null;
  if (event.key === "ArrowDown") {
    targetIndex = (currentIndex + 1) % workspaces.length;
  } else if (event.key === "ArrowUp") {
    targetIndex = (currentIndex - 1 + workspaces.length) % workspaces.length;
  } else if (event.key === "Home") {
    targetIndex = 0;
  } else if (event.key === "End") {
    targetIndex = workspaces.length - 1;
  } else if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    activateHostWorkspace(currentWorkspace, { inputOrigin: "keyboard" });
    return true;
  } else {
    return false;
  }
  event.preventDefault();
  focusHostWorkspaceRailItem(workspaces[targetIndex]);
  return true;
}

function closeHostWorkspaceOverlay({ restoreFocus = true } = {}) {
  if (hostNarrowToolSheetUsesOverlay() && state.hostWorkspaceOverlayOpen) {
    rememberHostWorkspaceScrollPosition();
    state.hostWorkspaceOverlayOpen = false;
    renderHostWorkspaceSelection();
    if (restoreFocus) {
      focusHostWorkspaceRailItem(state.activeHostWorkspace);
    }
    return true;
  }
  if (
    state.activeHostWorkspace !== "request"
    || !state.hostWorkspaceOverlayOpen
    || !hostRequestWorkspaceUsesOverlay()
  ) {
    return false;
  }
  rememberHostWorkspaceScrollPosition("request");
  state.hostWorkspaceOverlayOpen = false;
  renderHostWorkspaceSelection();
  if (restoreFocus) {
    state.focusedHostWorkspace = "request";
    focusHostWorkspaceRailItem("request");
  }
  return true;
}

function closeHighestRequestTaskLayerForEscape() {
  if (state.bindingIntent) {
    closeBindingModal();
    return true;
  }
  if (state.gatchaFavlistIntent) {
    closeGatchaFavlistModal();
    return true;
  }
  if (elements.poolConfigModal && !elements.poolConfigModal.classList.contains("hidden")) {
    closePoolConfigModal();
    return true;
  }
  if (elements.bilikaraSecretModal && !elements.bilikaraSecretModal.classList.contains("hidden")) {
    closeBilikaraSecretModal();
    return true;
  }
  if (elements.developerTagResetModal && !elements.developerTagResetModal.classList.contains("hidden")) {
    closeDeveloperTagResetModal();
    return true;
  }
  if (state.requestWorkspaceExpansion) {
    if (searchDetailController?.isOpen?.()) return false;
    if (state.ratingPromptElement) {
      closeRatingPrompt({ submit: false });
      return true;
    }
    return closeExpandedRequestWorkspace();
  }
  if (state.catalogAdvancedTool) {
    state.catalogAdvancedTool = "";
    syncDiscoverModeSelection();
    restoreRequestScrollPosition();
    elements.catalogAdvancedMenu?.querySelector("summary")?.focus({ preventScroll: true });
    return true;
  }
  if (state.ratingPromptElement) {
    closeRatingPrompt({ submit: false });
    return true;
  }
  return false;
}

function closeOrdinaryPopoverForEscape() {
  const infoTrigger = document.querySelector(
    ".cache-advanced-info.is-visible .cache-advanced-info-button",
  );
  if (closeCacheAdvancedInfo()) {
    infoTrigger?.focus({ preventScroll: true });
    return true;
  }
  if (state.playerFullscreenRemotePinned) {
    setPlayerFullscreenRemotePinned(false);
    elements.playerFullscreenButton?.focus({ preventScroll: true });
    return true;
  }
  if (state.remoteQrPinned) {
    setRemoteQrPinned(false, { dismissTransient: true });
    elements.remoteMiniTrigger?.focus({ preventScroll: true });
    elements.remoteMiniControl?.classList.add("is-qr-dismissed");
    return true;
  }
  if (state.cacheSettingsOpen) {
    state.cacheSettingsOpen = false;
    syncCachePanelVisibility();
    elements.cacheSettingsToggle?.focus({ preventScroll: true });
    return true;
  }
  if (state.presentationSettingsOpen) {
    state.presentationSettingsOpen = false;
    syncPresentationPanelVisibility();
    elements.presentationSettingsToggle?.focus({ preventScroll: true });
    return true;
  }
  if (elements.catalogAdvancedMenu?.open) {
    elements.catalogAdvancedMenu.open = false;
    elements.catalogAdvancedMenu.querySelector("summary")?.focus({ preventScroll: true });
    return true;
  }
  return false;
}

function stageControlsAreInline() {
  return elements.appShell?.dataset.stageControlsLayout?.startsWith("inline") === true;
}

function measureStageControlTrayNaturalSize(width, { layout = "", density = "" } = {}) {
  if (!elements.stageControlTray) {
    return { width: 0, height: 0, contentFits: false };
  }
  const tray = elements.stageControlTray;
  const previousLayout = elements.appShell?.dataset.stageControlsLayout;
  const previousDensity = elements.appShell?.dataset.stageControlDensity;
  const previousStyle = tray.getAttribute("style");
  const previousHidden = tray.hidden;
  if (layout && elements.appShell) {
    elements.appShell.dataset.stageControlsLayout = layout;
  }
  if (density && elements.appShell) {
    elements.appShell.dataset.stageControlDensity = density;
  }
  tray.classList.add("is-measuring");
  tray.hidden = false;
  tray.style.width = `${Math.max(280, Math.round(width))}px`;
  tray.style.maxHeight = "none";
  if (state.performanceRecording) state.performanceRecording.counts.tray_write_read_passes++;
  const visibleChildren = (container) => [...(container?.children || [])]
    .filter((child) => !child.hidden && (child.offsetWidth || child.offsetHeight));
  const controlsStayOnOneRow = [
    ...tray.querySelectorAll(".av-sync-controls, .volume-controls"),
  ].every((controls) => {
    const children = visibleChildren(controls);
    if (children.length < 2) {
      return true;
    }
    const controlsRect = controls.getBoundingClientRect();
    const centers = children.map((child) => {
      const rect = child.getBoundingClientRect();
      return rect.top + (rect.height / 2);
    });
    const childrenStayInside = children.every((child) => {
      const rect = child.getBoundingClientRect();
      return rect.left >= controlsRect.left - 1 && rect.right <= controlsRect.right + 1;
    });
    return Math.max(...centers) - Math.min(...centers) <= 2
      && controls.scrollWidth <= controls.clientWidth + 1
      && childrenStayInside;
  });
  const panelColumnsStayAligned = [...tray.querySelectorAll(".av-sync-panel")]
    .every((panel) => {
      const copy = panel.querySelector(".av-sync-copy")?.getBoundingClientRect?.();
      const controls = panel.querySelector(".av-sync-controls")?.getBoundingClientRect?.();
      return copy && controls && (
        (controls.left >= copy.right - 1
          && Math.min(copy.bottom, controls.bottom) - Math.max(copy.top, controls.top) > 0)
        || (controls.top >= copy.bottom - 1 && controls.left >= panel.getBoundingClientRect().left - 1)
      );
    });
  const labelledButtonsFit = [...tray.querySelectorAll("button")]
    .filter((button) => !button.hidden && (button.offsetWidth || button.offsetHeight))
    .every((button) => button.scrollWidth <= button.clientWidth + 1);
  const size = {
    width: Math.ceil(tray.scrollWidth || width),
    // scrollHeight excludes borders; max-height uses the border box. Measuring
    // the untransformed box avoids a permanent two-pixel vertical overflow.
    height: Math.max(tray.offsetHeight, tray.scrollHeight + tray.offsetHeight - tray.clientHeight),
    contentFits: controlsStayOnOneRow && panelColumnsStayAligned && labelledButtonsFit,
  };
  tray.classList.remove("is-measuring");
  tray.hidden = previousHidden;
  if (previousStyle === null) {
    tray.removeAttribute("style");
  } else {
    tray.setAttribute("style", previousStyle);
  }
  if (elements.appShell) {
    if (previousLayout === undefined) {
      delete elements.appShell.dataset.stageControlsLayout;
    } else {
      elements.appShell.dataset.stageControlsLayout = previousLayout;
    }
    if (previousDensity === undefined) {
      delete elements.appShell.dataset.stageControlDensity;
    } else {
      elements.appShell.dataset.stageControlDensity = previousDensity;
    }
  }
  return size;
}

function findStageControlFit(width, { layout = "" } = {}) {
  if (state.performanceRecording) state.performanceRecording.counts.control_fit++;
  const availableWidth = Math.max(0, Number(width || 0));
  const densities = ["full", "compact", "plain"];
  let fallback = { density: "plain", size: { width: 0, height: 0, contentFits: false } };
  for (const density of densities) {
    const size = measureStageControlTrayNaturalSize(availableWidth, { layout, density });
    fallback = { density, size };
    if (size.contentFits && size.width <= availableWidth + 1) {
      return fallback;
    }
  }
  return fallback;
}

function clearStageControlTrayPosition() {
  if (!elements.stageControlTray) {
    return;
  }
  for (const property of ["left", "top", "width", "maxHeight", "transformOrigin"]) {
    elements.stageControlTray.style[property] = "";
  }
  delete elements.stageControlTray.dataset.popoverDirection;
}

function positionStageControlTray() {
  if (!elements.stageControlTray || !elements.stageControlsToggle || stageControlsAreInline()) {
    clearStageControlTrayPosition();
    return;
  }
  const anchor = elements.stageControlsToggle.getBoundingClientRect();
  const toolbar = elements.topbar?.getBoundingClientRect();
  const viewportInset = 12;
  const popupGap = 10;
  const topBoundary = Math.max(viewportInset, Number(toolbar?.bottom || 0) + 8);
  const stageBounds = (
    elements.playerPanel?.getBoundingClientRect?.()
    || elements.leftColumn?.getBoundingClientRect?.()
    || { left: viewportInset, right: window.innerWidth - viewportInset }
  );
  const boundsLeft = Math.max(viewportInset, stageBounds.left);
  const boundsRight = Math.min(window.innerWidth - viewportInset, stageBounds.right);
  const availableWidth = Math.max(
    280,
    Math.min(860, window.innerWidth - (viewportInset * 2), boundsRight - boundsLeft),
  );
  const width = availableWidth;
  const popupFit = findStageControlFit(width, { layout: "popup" });
  if (elements.appShell) {
    elements.appShell.dataset.stageControlDensity = popupFit.density;
  }
  const naturalHeight = popupFit.size.height || 520;
  const spaceBelow = Math.max(0, window.innerHeight - anchor.bottom - viewportInset - popupGap);
  const spaceAbove = Math.max(0, anchor.top - topBoundary - popupGap);
  const direction = spaceBelow >= naturalHeight ? "down" : "up";
  const directionSpace = direction === "down" ? spaceBelow : spaceAbove;
  const maxHeight = Math.max(120, Math.min(naturalHeight, directionSpace));
  const left = Math.max(
    boundsLeft,
    Math.min(anchor.left, boundsRight - width),
  );
  const top = direction === "down"
    ? anchor.bottom + popupGap
    : Math.max(topBoundary, anchor.top - popupGap - maxHeight);
  state.stageControlTrayDirection = direction;
  elements.stageControlTray.dataset.popoverDirection = direction;
  elements.stageControlTray.style.left = `${Math.round(left)}px`;
  elements.stageControlTray.style.top = `${Math.round(top)}px`;
  elements.stageControlTray.style.width = `${Math.round(width)}px`;
  elements.stageControlTray.style.maxHeight = `${Math.round(maxHeight)}px`;
  elements.stageControlTray.style.transformOrigin = direction === "down" ? "0 0" : "0 100%";
  if (typeof schedulePlaybackContextualTooltipPositionSync === "function") {
    schedulePlaybackContextualTooltipPositionSync();
  }
}

function setStageControlTrayOpen(open, { restoreFocus = false, moveFocus = true } = {}) {
  if (state.stageControlTrayFocusHandler && elements.stageControlTray) {
    elements.stageControlTray.removeEventListener("transitionend", state.stageControlTrayFocusHandler);
    state.stageControlTrayFocusHandler = null;
  }
  state.stageControlTrayOpen = Boolean(open);
  const inline = stageControlsAreInline();
  if (state.stageControlTrayOpen) {
    if (!inline) {
      closeCacheAdvancedInfo();
      setRemoteQrPinned(false, { dismissTransient: true });
      state.cacheSettingsOpen = false;
      state.presentationSettingsOpen = false;
      syncCachePanelVisibility();
      syncPresentationPanelVisibility();
    }
    if (elements.stageControlTray) {
      elements.stageControlTray.hidden = false;
      elements.stageControlTray.inert = false;
      elements.stageControlTray.setAttribute("aria-hidden", "false");
      elements.stageControlTray.setAttribute("role", inline ? "region" : "dialog");
      if (inline) {
        elements.stageControlTray.removeAttribute("aria-modal");
      } else {
        elements.stageControlTray.setAttribute("aria-modal", "true");
      }
    }
    if (elements.stageControlBackdrop) {
      elements.stageControlBackdrop.hidden = inline;
      elements.stageControlBackdrop.inert = inline;
      elements.stageControlBackdrop.setAttribute("aria-hidden", String(inline));
    }
    positionStageControlTray();
  }
  elements.stageControlTray?.classList.toggle("is-open", state.stageControlTrayOpen);
  elements.stageControlsToggle?.setAttribute("aria-expanded", String(state.stageControlTrayOpen));
  if (state.stageControlTrayOpen && !inline && moveFocus) {
    const focusCloseAfterOpen = (event) => {
      if (event.target !== elements.stageControlTray || event.propertyName !== "opacity") {
        return;
      }
      elements.stageControlTray.removeEventListener("transitionend", focusCloseAfterOpen);
      state.stageControlTrayFocusHandler = null;
      if (state.stageControlTrayOpen && !elements.stageControlTray.inert) {
        elements.stageControlsClose?.focus({ preventScroll: true });
      }
    };
    state.stageControlTrayFocusHandler = focusCloseAfterOpen;
    elements.stageControlTray?.addEventListener("transitionend", focusCloseAfterOpen);
    elements.stageControlsClose?.focus({ preventScroll: true });
    window.requestAnimationFrame(() => {
      if (state.stageControlTrayOpen && !elements.stageControlTray?.inert) {
        elements.stageControlsClose?.focus({ preventScroll: true });
      }
    });
    return;
  }
  if (state.stageControlTrayOpen) {
    return;
  }
  if (elements.stageControlTray) {
    elements.stageControlTray.hidden = true;
    elements.stageControlTray.inert = true;
    elements.stageControlTray.setAttribute("aria-hidden", "true");
  }
  if (elements.stageControlBackdrop) {
    elements.stageControlBackdrop.hidden = true;
    elements.stageControlBackdrop.inert = true;
    elements.stageControlBackdrop.setAttribute("aria-hidden", "true");
  }
  if (restoreFocus) {
    elements.stageControlsToggle?.focus({ preventScroll: true });
  }
}

// Shared by desktop and Android: wrap only complete titles, otherwise use
// the existing short-overflow motion or continuous long-title loop.
function measureCurrentTitle({allowTwoLines, titleHeightSlack}) {
  if (state.performanceRecording) state.performanceRecording.counts.title++;
  const titleNode = elements.currentTitle;
  const titleTextNode = elements.currentTitleText || titleNode;
  const titleStyle = titleNode ? window.getComputedStyle(titleNode) : null;
  const titleTextStyle = titleTextNode ? window.getComputedStyle(titleTextNode) : null;
  const titlePaintPadding = (parseFloat(titleTextStyle?.paddingTop) || 0)
    + (parseFloat(titleTextStyle?.paddingBottom) || 0);
  const titleLineHeight = parseFloat(titleStyle?.lineHeight || "0") || 0;
  const titleAvailableWidth = titleNode?.clientWidth || 0;
  const titleNaturalWidth = titleTextNode?.scrollWidth || 0;
  const titleOverflowDistance = Math.max(0, titleNaturalWidth - titleAvailableWidth);
  const titleOverflowsSingleLine = titleOverflowDistance > 1;
  let titleNaturalWrappedHeight = titleLineHeight;
  if (allowTwoLines && titleOverflowsSingleLine && titleNode && titleTextNode) {
    titleNode.classList.add("is-measuring-two-line");
    if (state.performanceRecording) state.performanceRecording.counts.title_write_read_passes++;
    titleNaturalWrappedHeight = titleTextNode.scrollHeight - titlePaintPadding;
    titleNode.classList.remove("is-measuring-two-line");
  }
  const titleFitsWithinTwoLines = titleNaturalWrappedHeight <= (titleLineHeight * 2) + 1;
  const titleCanUseTwoLines = allowTwoLines
    && titleOverflowsSingleLine
    && titleFitsWithinTwoLines
    && titleLineHeight > 0
    && titleHeightSlack >= titleLineHeight + 4;
  titleNode?.classList.toggle("is-two-line", titleCanUseTwoLines);
  if (titleNode) {
    titleNode.dataset.visibleLines = titleCanUseTwoLines ? "2" : "1";
    titleNode.dataset.singleLineOverflow = String(titleOverflowsSingleLine);
    titleNode.dataset.fitsWithinTwoLines = String(titleFitsWithinTwoLines);
    titleNode.dataset.naturalWrappedHeight = String(Math.round(titleNaturalWrappedHeight * 100) / 100);
    titleNode.dataset.heightSlack = String(Math.round(titleHeightSlack * 100) / 100);
  }
  if (titleOverflowsSingleLine && !titleCanUseTwoLines && titleNode) {
    const durationSeconds = Math.max(6, Math.min(16, 3 + (titleOverflowDistance / 28)));
    titleNode.style.setProperty("--host-current-title-marquee-offset", `${-titleOverflowDistance}px`);
    titleNode.style.setProperty("--host-current-title-marquee-duration", `${durationSeconds}s`);
    titleNode.classList.add("is-scrolling");
    globalThis.BilikaraTextMarquee?.configure(titleNode, titleTextNode, titleAvailableWidth, titleNaturalWidth);
  } else {
    globalThis.BilikaraTextMarquee?.reset(titleNode, titleTextNode);
  }
  return titleCanUseTwoLines;
}

function measurePersistentStage() {
  state.stageMeasureFrame = null;
  const recording = state.performanceRecording;
  if (state.stageLayoutFrozen) {
    if (recording) recording.counts.frozen_skips++;
    return elements.appShell?.dataset.stageMode;
  }
  return recording ? recording.measure(fitPersistentStage) : fitPersistentStage();
}

function fitPersistentStage() {
  if (!elements.appShell || !elements.leftColumn || !elements.playerPanel) {
    return "compact";
  }
  const columns = syncHostColumnAdmission();
  const titleNode = elements.currentTitle;
  titleNode?.classList.remove("is-two-line", "is-scrolling");
  titleNode?.style.removeProperty("--host-current-title-marquee-offset");
  titleNode?.style.removeProperty("--host-current-title-marquee-duration");
  if (titleNode) {
    titleNode.dataset.visibleLines = "1";
  }
  if (globalThis.BilikaraHostLayout?.isPortrait()) {
    // Phone controls scroll independently, leaving room for a complete two-line title.
    measureCurrentTitle({allowTwoLines: true, titleHeightSlack: Infinity});
    const changed = elements.appShell.dataset.stageControlsLayout !== "inline";
    elements.appShell.dataset.stageMode = "portrait";
    elements.appShell.dataset.stageControlsLayout = "inline";
    elements.appShell.dataset.stageControlDensity = "compact";
    elements.playerPanel.style.removeProperty("--stage-frame-inline-size");
    elements.playerPanel.style.removeProperty("--stage-frame-block-size");
    if (state.performanceRecording) state.performanceRecording.counts.frame_writes++;
    if (changed || !state.stageControlTrayOpen) {
      clearStageControlTrayPosition();
      setStageControlTrayOpen(true, {moveFocus: false});
    }
    syncAudioVariantOverflow();
    const groups = Array.from(elements.stageExtendedControls?.children || [])
      .filter(group => !group.hidden && group.offsetHeight);
    const lastGroup = groups[groups.length - 1];
    if (lastGroup && elements.stageControlTray) {
      const end = lastGroup.getBoundingClientRect();
      const controls = elements.stageExtendedControls.getBoundingClientRect();
      const trayStyle = getComputedStyle(elements.stageControlTray);
      const scrollInsets = (parseFloat(trayStyle.paddingTop)||0) + (parseFloat(trayStyle.paddingBottom)||0);
      const minimum = `${Math.ceil(end.height + Math.max(0, controls.bottom - end.bottom) + scrollInsets)}px`;
      if (elements.stageControlTray.style.getPropertyValue("--stage-controls-min-block-size") !== minimum) {
        elements.stageControlTray.style.setProperty("--stage-controls-min-block-size", minimum);
      }
    }
    return "portrait";
  }
  elements.stageControlTray?.style.removeProperty("--stage-controls-min-block-size");
  const narrowShell = columns !== "two";
  const presentationActive = presentationCompositionActive() || networkOutputOwnsPlayback();
  const presentationContextChanged = state.stageMeasuredPresentationActive !== presentationActive;
  state.stageMeasuredPresentationActive = presentationActive;
  const panelStyle = window.getComputedStyle(elements.playerPanel);
  const panelPaddingInline = (parseFloat(panelStyle.paddingLeft) || 0)
    + (parseFloat(panelStyle.paddingRight) || 0);
  const panelPaddingBlock = (parseFloat(panelStyle.paddingTop) || 0)
    + (parseFloat(panelStyle.paddingBottom) || 0);
  const panelGap = parseFloat(panelStyle.rowGap || panelStyle.gap) || 0;
  const innerWidth = Math.max(0, elements.playerPanel.clientWidth - panelPaddingInline);
  const innerHeight = Math.max(0, elements.playerPanel.clientHeight - panelPaddingBlock);
  let headerHeight = elements.playerPanel.querySelector(".panel-head")?.getBoundingClientRect().height || 0;
  const variantHeight = elements.audioVariantAnchor && !elements.audioVariantAnchor.hidden
    ? elements.audioVariantAnchor.getBoundingClientRect().height
    : 0;
  // Native local engines show the same transport row below the stage; its
  // height is reserved whenever it is displayed, not only for dual-screen.
  const presentationControlsHeight = elements.presentationHostControls
    && !elements.presentationHostControls.hidden
    ? elements.presentationHostControls.getBoundingClientRect().height
    : 0;
  const persistentRowGapCount = (variantHeight > 0 ? 3 : 2)
    + (presentationControlsHeight > 0 ? 1 : 0);
  const toggleHeight = elements.stageControlsToggle?.getBoundingClientRect().height || 40;
  const fullFrameWidth = innerWidth;
  const fullFrameHeight = fullFrameWidth * (9 / 16);
  const inlineFit = findStageControlFit(innerWidth, { layout: "inline" });
  const inlineTraySize = inlineFit.size;
  const trayHeight = inlineTraySize.height;
  const inlineWidthSlack = innerWidth - inlineTraySize.width;
  const minimumPresentationFrameHeight = Math.min(
    fullFrameHeight,
    Math.max(180, Math.min(260, fullFrameHeight)),
  );
  const desiredInlineFrameHeight = presentationActive
    ? minimumPresentationFrameHeight
    : fullFrameHeight;
  const inlineHeightSlack = innerHeight - (
    headerHeight
      + variantHeight
      + presentationControlsHeight
      + desiredInlineFrameHeight
      + trayHeight
      + (panelGap * persistentRowGapCount)
  );
  // `findStageControlFit` measures the tray at exactly `innerWidth`, so the
  // horizontal slack is intentionally zero whenever the controls fit. Use
  // the vertical slack as the hysteresis signal in that case; otherwise a
  // permanently-zero min() would prevent a popup from ever returning inline.
  const inlineFitSlack = inlineWidthSlack >= -1
    ? inlineHeightSlack
    : Math.min(inlineWidthSlack, inlineHeightSlack);
  const fullFrameWithInlineControlsFits = inlineWidthSlack >= -1
    && inlineTraySize.contentFits
    && trayHeight > 0
    && inlineHeightSlack >= -1;
  const previousLayout = elements.appShell.dataset.stageControlsLayout;
  const fitHysteresis = 16;
  const minimumControlHeight = Math.min(trayHeight, 112 * (parseFloat(window.getComputedStyle(document.documentElement).fontSize) || 16) / 16);
  const availableInlineHeight = innerHeight - headerHeight - variantHeight
    - presentationControlsHeight - desiredInlineFrameHeight - (panelGap * persistentRowGapCount);
  const scrollableControlsFit = !narrowShell && inlineWidthSlack >= -1
    && inlineTraySize.contentFits && trayHeight > 0
    && availableInlineHeight >= minimumControlHeight;
  const inlineControls = scrollableControlsFit || (narrowShell
    ? fullFrameWithInlineControlsFits
    : presentationContextChanged
      ? fullFrameWithInlineControlsFits
      : previousLayout === "inline"
        ? fullFrameWithInlineControlsFits || inlineFitSlack >= -fitHysteresis
        : previousLayout === "popup"
          ? fullFrameWithInlineControlsFits && inlineFitSlack >= fitHysteresis
          : fullFrameWithInlineControlsFits);
  const controlLayout = !inlineControls ? "popup" : narrowShell ? "inline"
    : fullFrameWithInlineControlsFits ? "inline-natural" : "inline-scrollable";
  const popupHeightSlack = innerHeight - (
    headerHeight
      + variantHeight
      + presentationControlsHeight
      + fullFrameHeight
      + toggleHeight
      + (panelGap * persistentRowGapCount)
  );
  const titleHeightSlack = scrollableControlsFit
    ? availableInlineHeight - minimumControlHeight
    : inlineControls ? inlineHeightSlack : popupHeightSlack;
  const titleCanUseTwoLines = measureCurrentTitle({allowTwoLines: !narrowShell, titleHeightSlack});
  if (titleCanUseTwoLines) {
    headerHeight = elements.playerPanel.querySelector(".panel-head")?.getBoundingClientRect().height || headerHeight;
  }
  const popupFit = inlineControls
    ? inlineFit
    : findStageControlFit(Math.min(860, Math.max(280, window.innerWidth - 24)), { layout: "popup" });
  const controlDensity = popupFit.density;
  const controlRegionHeight = controlLayout === "inline-scrollable"
    ? Math.max(minimumControlHeight, innerHeight - headerHeight - variantHeight
      - presentationControlsHeight - desiredInlineFrameHeight - (panelGap * persistentRowGapCount))
    : trayHeight;
  const reservedControlsHeight = inlineControls
    ? headerHeight + variantHeight + presentationControlsHeight
      + controlRegionHeight + (panelGap * persistentRowGapCount)
    : headerHeight + variantHeight + presentationControlsHeight
      + toggleHeight + (panelGap * persistentRowGapCount);
  const frameHeight = Math.max(0, Math.min(fullFrameHeight, innerHeight - reservedControlsHeight));
  const frameWidth = Math.max(0, Math.min(fullFrameWidth, frameHeight * (16 / 9)));
  const mode = narrowShell
    ? "narrow"
    : inlineControls
      ? "full"
      : "compact";
  const previousMode = elements.appShell.dataset.stageMode;
  elements.appShell.dataset.stageMode = mode;
  elements.appShell.dataset.stageControlsLayout = controlLayout;
  elements.appShell.dataset.stageControlDensity = controlDensity;
  elements.playerPanel.style.setProperty("--stage-frame-inline-size", `${Math.floor(frameWidth)}px`);
  elements.playerPanel.style.setProperty("--stage-frame-block-size", `${Math.floor(frameHeight)}px`);
  elements.playerPanel.style.setProperty("--stage-control-region-block-size", `${Math.floor(controlRegionHeight)}px`);
  if (state.performanceRecording) state.performanceRecording.counts.frame_writes++;
  if (previousLayout !== controlLayout) {
    if (inlineControls) {
      state.stageControlInlineCollapsed = false;
      clearStageControlTrayPosition();
      setStageControlTrayOpen(true, { moveFocus: false });
    } else {
      setStageControlTrayOpen(false, { moveFocus: false });
    }
  } else if (inlineControls && !state.stageControlTrayOpen) {
    state.stageControlInlineCollapsed = false;
    setStageControlTrayOpen(true, { moveFocus: false });
  } else if (state.stageControlTrayOpen && !inlineControls) {
    positionStageControlTray();
  }
  syncAudioVariantOverflow();
  return mode;
}

function schedulePersistentStageMeasurement() {
  if (state.stageLayoutFrozen) {
    if (state.performanceRecording) state.performanceRecording.counts.frozen_skips++;
    return;
  }
  if (state.stageMeasureFrame !== null) return;
  state.stageMeasureFrame = window.requestAnimationFrame(measurePersistentStage);
}

function initializePersistentStageFitting() {
  if (typeof ResizeObserver === "function") {
    state.stageResizeObserver?.disconnect?.();
    state.stageResizeObserver = new ResizeObserver(function onStageResize() {
      if (state.performanceRecording) state.performanceRecording.counts.stage_resize++;
      schedulePersistentStageMeasurement();
    });
    state.stageResizeObserver.observe(elements.leftColumn);
    state.stageResizeObserver.observe(elements.playerPanel);
    if (elements.audioVariantAnchor) {
      state.stageResizeObserver.observe(elements.audioVariantAnchor);
    }
    Array.from(elements.stageExtendedControls?.children || []).forEach(group => state.stageResizeObserver.observe(group));
    state.queueScrollResizeObserver?.disconnect?.();
    queueRowHeights.clear();
    queueCapacityDirty = true;
    state.queueScrollResizeObserver = new ResizeObserver(function onQueueResize(entries) {
      if (state.performanceRecording) state.performanceRecording.counts.queue_resize++;
      for (const entry of entries) {
        if (!entry.target.classList.contains("song-item") || entry.target.parentElement !== elements.playlist) continue;
        const box = Array.isArray(entry.borderBoxSize) ? entry.borderBoxSize[0] : entry.borderBoxSize;
        const height = box?.blockSize || entry.target.offsetHeight;
        if (height > 0) queueRowHeights.set(entry.target, height);
      }
      queueCapacityDirty = true;
      scheduleQueueScrollOwnershipSync();
    });
    state.queueScrollResizeObserver.observe(elements.listStage);
    state.queueScrollResizeObserver.observe(elements.playlist);
    state.queueScrollResizeObserver.observe(elements.queueCurrent);
    elements.playlist.querySelectorAll(".song-item").forEach(node => state.queueScrollResizeObserver.observe(node));
  }
  schedulePersistentStageMeasurement();
  scheduleQueueScrollOwnershipSync();
  document.querySelectorAll(".history-list, .source-browse-scroll").forEach(observeHostScrollInsets);
}

function renderWindowMaximizeState(maximized) {
  document.body.classList.toggle("is-tauri-maximized", maximized);
  const button = elements.windowMaximize;
  if (!button) return;
  const key = maximized ? "window.restore" : "window.maximize";
  const nativeWindows = document.body.dataset.tauriPlatform === "windows";
  if (nativeWindows) delete button.dataset.i18nTitle;
  else button.dataset.i18nTitle = key;
  button.dataset.i18nAriaLabel = key;
  setElementTitle(button, nativeWindows ? "" : t(key));
  setElementAttribute(button, "aria-label", t(key));
  button.querySelector(".window-maximize-icon")?.toggleAttribute("hidden", maximized);
  button.querySelector(".window-restore-icon")?.toggleAttribute("hidden", !maximized);
}

function initializeNativeMaximizeRegion(appWindow) {
  const invoke = tauriInvoke();
  const button = elements.windowMaximize;
  if (typeof invoke !== "function" || !button || typeof appWindow.listen !== "function") return;
  let frame = null;
  let sent = "";
  let pending = false;
  let dirty = false;
  const update = async () => {
    frame = null;
    if (pending) { dirty = true; return; }
    const rect = button.getBoundingClientRect();
    const scale = window.devicePixelRatio || 1;
    const visible = rect.width > 0 && rect.height > 0 && !button.disabled
      && !elements.windowControls.hidden && !isPlayerPanelFullscreen()
      && !presentationCompositionActive();
    const region = visible ? {
      x: Math.round(rect.left * scale), y: Math.round(rect.top * scale),
      width: Math.round(rect.width * scale), height: Math.round(rect.height * scale),
    } : null;
    const signature = JSON.stringify(region);
    if (sent === signature) return;
    pending = true;
    try {
      await invoke("set_window_maximize_region", { region });
      sent = signature;
    } catch {
      // Keep the accessible DOM button working if native integration is absent.
      button.classList.remove("is-native-hovered");
    } finally {
      pending = false;
      if (dirty) { dirty = false; schedule(); }
    }
  };
  const schedule = () => {
    if (frame === null) frame = window.requestAnimationFrame(update);
  };
  appWindow.listen("bilikara:maximize-hover", ({ payload }) => {
    button.classList.toggle("is-native-hovered", payload === true);
  }).then(() => {
    // Install the native surface only after its hover listener is ready.
    if (typeof ResizeObserver === "function") {
      const observer = new ResizeObserver(schedule);
      observer.observe(elements.windowControls);
      observer.observe(elements.topbar);
    }
    window.addEventListener("resize", () => { sent = ""; schedule(); });
    window.addEventListener("focus", schedule);
    document.addEventListener("bilikara:i18n", schedule);
    document.fonts?.ready.then(schedule);
    schedule();
  }).catch(() => {});
}

function initializeWindowChrome() {
  if (document.documentElement?.dataset?.nativeHost === "true" && document.documentElement?.dataset?.hostPlatform !== "desktop") return;
  const tauriWindowApi = window.__TAURI__?.window;
  const appWindow = tauriWindowApi?.getCurrentWindow?.();
  const userAgent = String(navigator.userAgent || "");
  const platform = /Windows/i.test(userAgent)
    ? "windows"
    : /Macintosh|Mac OS X/i.test(userAgent)
      ? "macos"
      : "linux";
  const renderedPlatform = appWindow ? platform : "browser";
  document.documentElement.dataset.tauriPlatform = renderedPlatform;
  document.body.dataset.tauriPlatform = renderedPlatform;
  if (!appWindow) {
    return;
  }
  if (platform === "macos") {
    // The native titlebar owns primary dragging, including inactive windows.
    // Spare non-interactive header content remains draggable as well; menus
    // and controls retain their own pointer interactions.
    elements.topbar?.setAttribute("data-tauri-drag-region", "deep");
    elements.topbar?.querySelectorAll('[role="dialog"], [role="menu"], [role="tooltip"], .cache-panel')
      .forEach(panel => panel.setAttribute("data-tauri-drag-region", "false"));
  }
  let frameStateRequest = 0;
  const syncWindowFrameState = () => {
    if (platform !== "windows" || typeof appWindow.isMaximized !== "function") {
      return Promise.resolve();
    }
    const request = ++frameStateRequest;
    return appWindow.isMaximized()
      .then((maximized) => {
        if (request === frameStateRequest) renderWindowMaximizeState(Boolean(maximized));
      })
      .catch(() => {});
  };
  const toggleWindowMaximize = () => appWindow.toggleMaximize()
    .then(syncWindowFrameState)
    .catch(() => {});
  const handleWindowGeometryChange = () => {
    syncWindowFrameState();
    void syncNativePlayerFullscreen(appWindow);
    schedulePresentationDisplayRefreshFromWindowEvent();
  };
  const resizeListener = appWindow.onResized?.(handleWindowGeometryChange);
  resizeListener?.catch?.(() => {});
  const moveListener = appWindow.onMoved?.(schedulePresentationDisplayRefreshFromWindowEvent);
  moveListener?.catch?.(() => {});
  const scaleListener = appWindow.onScaleChanged?.(schedulePresentationDisplayRefreshFromWindowEvent);
  scaleListener?.catch?.(() => {});
  window.addEventListener("focus", schedulePresentationDisplayRefreshFromWindowEvent);
  if (platform === "windows") {
    elements.windowControls.hidden = false;
    let focusChanged = false;
    const focusListener = appWindow.onFocusChanged?.(({ payload }) => {
      focusChanged = true;
      document.body.dataset.windowFocused = String(Boolean(payload));
    });
    focusListener?.catch?.(() => {});
    appWindow.isFocused?.().then((focused) => {
      if (!focusChanged) document.body.dataset.windowFocused = String(Boolean(focused));
    }).catch(() => {});
    initializeNativeMaximizeRegion(appWindow);
    elements.windowMinimize?.addEventListener("click", () => appWindow.minimize().catch(() => {}));
    elements.windowMaximize?.addEventListener("click", toggleWindowMaximize);
    elements.windowClose?.addEventListener("click", () => appWindow.close().catch(() => {}));
    syncWindowFrameState();
  }
  let nativeDragDoubleClick = false;
  elements.topbar?.addEventListener("mousedown", (event) => {
    const target = event.target instanceof Element ? event.target : null;
    // Tauri handles the second press, before dblclick. Maximizing can move
    // the drag region away from the pointer, retargeting release/dblclick to
    // the header. Keep the press's owner instead of toggling a second time.
    // Every new press clears this even when the OS consumed the old release.
    nativeDragDoubleClick = event.button === 0 && event.detail === 2
      && Boolean(target?.closest("[data-tauri-drag-region]"));
  }, true);
  elements.topbar?.addEventListener("dblclick", (event) => {
    const nativeOwned = nativeDragDoubleClick;
    nativeDragDoubleClick = false;
    const target = event.target instanceof Element ? event.target : null;
    if (
      event.button !== 0
      || platform !== "windows"
      || nativeOwned
      || target?.closest("[data-tauri-drag-region]")
      || target?.closest("button, a, input, select, textarea, [role='button']")
    ) {
      return;
    }
    event.preventDefault();
    toggleWindowMaximize();
  }, true);
}

function initializeHostShell() {
  state.activeHostWorkspace = "request";
  state.focusedHostWorkspace = "request";
  state.hostWorkspaceOverlayOpen = false;
  state.requestSubview = "quick";

  state.focusedRequestSubview = state.requestSubview;
  state.searchMode = "shared";
  state.focusedSearchMode = "shared";
  renderHostWorkspaceSelection();
  renderGatchaWorkspace();
  initializeWindowChrome();
  initializePersistentStageFitting();
  if (typeof syncRequestSubviewSelection === "function") {
    syncRequestSubviewSelection();
  }
  try {
    window.localStorage?.removeItem("bilikara.layout.mode");
  } catch {
    // The retired Host preference is optional; responsive shell behavior is unconditional.
  }
}

function rememberedVolumePercent() {
  return Math.max(0, Math.min(500, Math.round(readLocalNumber(storageKeys.playerVolume, 1) * 100)));
}

function rememberedMuted() {
  return readLocalBoolean(storageKeys.playerMuted, false);
}

function syncLocalPlayerSettingsFromSnapshot(playerSettings) {
  const item = state.data?.current_item?.item_incarnation_id || "";
  if (state.playerSettingsWriteActive?.item === item
    || state.playerSettingsWrites?.some(write => write.item === item)) {
    return;
  }
  const volumePercent = Math.max(0, Math.min(500, Number(playerSettings?.volume_percent ?? 100)));
  state.localPlayerVolume = volumePercent / 100;
  state.localPlayerMuted = Boolean(playerSettings?.is_muted);
  persistLocalVolumePreferences();

  const { audio } = activeLocalPlayerElements();
  if (audio) {
    applyKeyShiftToAudio(audio);
  }
}

function markLocalVolumeWrite() {
  state.playerSettingsEchoSuppressUntil = 0;
  state.volumeSaveSeq += 1;
  return state.volumeSaveSeq;
}

function queueLocalPlayerSettingsWrite(path, body, options) {
  const item = state.data?.current_item?.item_incarnation_id || "";
  const receiverConnection = path === "/api/player/volume"
    ? globalThis.BilikaraVolumeControl?.receiverConnection(state.data?.media_output) ?? null
    : null;
  if (!state.playerSettingsWrites) state.playerSettingsWrites = [];
  return new Promise((resolve, reject) => {
    const tail = state.playerSettingsWrites.at(-1);
    if (["/api/player/volume", "/api/player/key-shift"].includes(path) && tail?.path === path
      && tail.receiverConnection === receiverConnection && (receiverConnection !== null || tail.item === item)) {
      // Keep the final slider value, including any earlier explicit volume
      // intent when the last operation only changes mute.
      Object.assign(tail.body, body);
      tail.waiters.push({resolve, reject});
    } else {
      state.playerSettingsWrites.push({path, body: {...body}, options, item, receiverConnection, waiters: [{resolve, reject}]});
    }
    if (!state.playerSettingsWriteActive) void drainLocalPlayerSettingsWrites();
  });
}

async function drainLocalPlayerSettingsWrites() {
  while (state.playerSettingsWrites.length) {
    const write = state.playerSettingsWrites.shift();
    state.playerSettingsWriteActive = write;
    try {
      const isCurrent = () => {
        const connection = globalThis.BilikaraVolumeControl?.receiverConnection(state.data?.media_output) ?? null;
        if (write.receiverConnection !== null) return write.receiverConnection === connection;
        return write.item === (state.data?.current_item?.item_incarnation_id || "")
          && (write.path !== "/api/player/volume" || connection === null);
      };
      const expected = write.receiverConnection === null
        ? {expected_item_incarnation_id: write.item}
        : {expected_receiver_connection: write.receiverConnection};
      const result = isCurrent()
        ? await apiPost(write.path, {...write.body, ...expected}, write.options)
        : null;
      write.waiters.forEach(waiter => waiter.resolve(isCurrent() ? result : null));
    } catch (error) {
      write.waiters.forEach(waiter => waiter.reject(error));
    } finally {
      state.playerSettingsWriteActive = null;
    }
  }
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
  if (raw === "请使用哔哩哔哩 App 扫码登录" || raw.includes("扫码登录") || raw.startsWith("请使用哔哩哔哩 App 扫码")) {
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
  if (raw === "共享曲库暂时不可用") return t("gatcha.catalogUnavailable");
  if (raw === "这个范围暂时没有歌曲") return t("gatcha.scopeEmpty");
  if (raw === "Invalid YouTube video link") return t("request.youtubeInvalid");
  if (raw === "Multiple YouTube videos found; paste one video link") return t("request.youtubeMultiple");
  const bbdownMessage = localizedBBDownLoginMessage(raw);
  if (bbdownMessage && bbdownMessage !== raw) {
    return bbdownMessage;
  }
  const gatchaMessage = localizedGatchaTaskMessage(raw);
  if (gatchaMessage && gatchaMessage !== raw) {
    return gatchaMessage;
  }
  const cacheMessage = localizedCacheMessage(raw);
  if (cacheMessage && cacheMessage !== raw) {
    return cacheMessage;
  }
  return raw;
}

async function parseApiResponse(response, requestUrl = "") {
  const status = Number(response?.status || 0);
  const responseOk = Boolean(response?.ok);
  const contentType = String(response?.headers?.get?.("content-type") || "").toLowerCase();
  const jsonContentType = contentType
    .split(";", 1)[0]
    .trim()
    .match(/^(?:application|text)\/(?:[a-z0-9.+-]*\+)?json$/);
  let responseUrl = String(response?.url || "");
  if (!responseUrl && requestUrl) {
    try {
      responseUrl = new URL(requestUrl, window.location?.href || undefined).href;
    } catch {
      responseUrl = String(requestUrl);
    }
  }
  const tauriAssetApiResponse = /^(?:tauri:\/\/localhost|https?:\/\/tauri\.localhost)\/api(?:\/|$)/i
    .test(responseUrl);

  if (!jsonContentType) {
    const error = new Error(t("error.nonJson"));
    error.kind = "non_json_response";
    error.status = status;
    error.contentType = contentType;
    error.responseUrl = responseUrl;
    error.backendNotReady = responseOk && tauriAssetApiResponse;
    throw error;
  }

  try {
    return await response.json();
  } catch (cause) {
    const error = new Error(t("error.invalidJson"));
    error.kind = "invalid_json_response";
    error.status = status;
    error.contentType = contentType;
    error.responseUrl = responseUrl;
    error.cause = cause;
    throw error;
  }
}

function shouldReportStateFetchError(error) {
  if (!state.hasValidStateResponse) {
    return !error?.backendNotReady;
  }
  return ["non_json_response", "invalid_json_response"].includes(error?.kind);
}

// Native iOS owns this JSON transport, independently of WK's media/network
// process. Android/Desktop/Remote and non-JSON resources keep ordinary fetch.
// Both paths execute the same Rust Host HTTP adapter exactly once.
async function fetchHostApi(url, options = {}) {
  const native=globalThis.BilikaraIosPlatform?.requestJson;
  if(typeof native!=='function')return fetch(url,options);
  let target;
  try{target=new URL(url,location.href);}catch{return fetch(url,options);}
  const method=String(options.method||'GET').toUpperCase(),headers=new Headers(options.headers);
  if(target.origin!==location.origin||!target.pathname.startsWith('/api/')||!['GET','POST'].includes(method)
    ||headers.has('Range')||[...headers.keys()].some(key=>!['content-type','accept','x-bilikara-client'].includes(key))
    ||/^\/api\/(?:playlist\/export|diagnostics\/file|media\/|purek\/stream)/.test(target.pathname))return fetch(url,options);
  let body;
  if(method==='POST'){
    try{body=JSON.parse(options.body);if(!body||typeof body!=='object'||Array.isArray(body))return fetch(url,options);}
    catch{return fetch(url,options);}
    if(new TextEncoder().encode(options.body).length>512*1024)return fetch(url,options);
  }
  const facts=state.hostHttpTransport||(state.hostHttpTransport={kind:'native',completed:0,failed:0,last_error:''});
  try{
    const reply=await native({method,path:target.pathname+target.search,client_id:headers.get('X-Bilikara-Client')||state.clientId||'',body},options.signal);
    facts.completed++;facts.last_error='';
    return new Response(JSON.stringify(reply.body),{status:reply.status,headers:{'Content-Type':'application/json'}});
  }catch(error){
    if(error.name==='AbortError')throw error;
    facts.failed++;facts.last_error=/^(?:native_api_[a-z_]+|ios_platform_[a-z_]+)$/.test(error.nativeTransportCode||error.message)?error.nativeTransportCode||error.message:'native_api_transport';
    const reported=new Error(t(facts.last_error.includes('timeout')?'error.requestTimeout':'error.requestFailed'));
    reported.hostTransportCode=facts.last_error;throw reported;
  }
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
    const response = await fetchHostApi(url, {
      method: "POST",
      headers: clientHeaders({ "Content-Type": "application/json" }),
      body: JSON.stringify(payload),
      ...(controller ? { signal: controller.signal } : {}),
    });
    const data = await parseApiResponse(response, url);
    if (!response.ok || !data.ok) {
      if (data.code === "queue_changed" && data.data && acceptHostStateSnapshot(data.data)) render();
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
    return false;
  }
  if (submissionKey) {
    state.ratingPendingKeys.add(submissionKey);
  }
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
  fetchHostApi("/api/rating/submit", {
    method: "POST",
    headers: clientHeaders({ "Content-Type": "application/json" }),
    body: JSON.stringify(payload),
    keepalive: true,
  }).then(async (response) => {
    const result = await response.json();
    if (!response.ok || result?.ok !== true || result?.success === false || result?.data?.success !== true) {
      throw new Error(result?.error || t("error.requestFailed"));
    }
    if (submissionKey) {
      if (result?.data?.queued) state.ratingQueuedKeys.add(submissionKey);
      else state.ratingSubmittedKeys.add(submissionKey);
      state.ratingSavedScores.set(submissionKey, payload.score);
      const entry = (state.data?.song_ratings || []).find(entry => entry.play_id === playId
        && (sessionUserId && entry.session_user_id ? entry.session_user_id === sessionUserId
          : String(entry.session_user_name || "").toLowerCase() === sessionUserName.toLowerCase()));
      if (entry && entry.status === "waiting") entry.score = payload.score;
    }
  }).catch((error) => {
    if (submissionKey) {
      state.ratingSubmittedKeys.delete(submissionKey);
    }
    state.ratingPromptSeenPlayIds.delete(playId);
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

function renderCurrentRatingButton(current) {
  const button = elements.openRatingButton;
  if (!button) return;
  button.disabled = false;
  const label = t("rating.rate");
  const title = t("rating.rateTitle");
  if (button.textContent !== label) button.textContent = label;
  if (button.title !== title) button.title = title;
  button.removeAttribute("aria-busy");
  refreshOpenRatingPrompt(current);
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
  const entry = (state.data?.song_ratings || []).find(entry => entry.play_id === ratingSubmissionPlayId(item)
    && ratingBelongsToUser(entry, item));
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
    && ratingSubmissionPlayId(items[key]) === selectedId) || (items.current ? "current" : "previous");
  const changed = (items[tab] ? ratingSubmissionPlayId(items[tab]) : "") !== selectedId;
  state.ratingPromptItems = items;
  state.ratingPromptActiveTab = tab;
  state.ratingPromptItem = items[tab];
  state.ratingPromptItemId = String(items[tab]?.id || "");
  const submissionKey = items[tab] ? ratingSubmissionKey(items[tab]) : "";
  if (changed || submissionKey !== state.ratingPromptSubmissionKey) state.ratingPromptScoreDirty = false;
  state.ratingPromptSubmissionKey = submissionKey;
  if (!state.ratingPromptScoreDirty || !isItemRateable(items[tab])) {
    state.ratingPromptScore = savedSongRatingScore(items[tab]);
    state.ratingPromptScoreDirty = false;
  }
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

function renderRatingStars() {
  const root = state.ratingPromptElement;
  if (!root) {
    return;
  }
  root.querySelectorAll("[data-rating-score]").forEach((button) => {
    const score = Number(button.dataset.ratingScore || "0");
    button.classList.toggle("active", score <= state.ratingPromptScore);
    button.setAttribute("aria-pressed", score === state.ratingPromptScore ? "true" : "false");
  });
}

function syncRatingPromptControls() {
  const root = state.ratingPromptElement;
  if (!root) return;
  const item = activeRatingPromptItem();
  const rateable = isItemRateable(item);
  root.querySelectorAll("[data-rating-tab]").forEach(button => {
    button.disabled = !state.ratingPromptItems?.[button.dataset.ratingTab]?.bvid;
    button.classList.toggle("active", button.dataset.ratingTab === state.ratingPromptActiveTab);
    button.setAttribute("aria-selected", String(button.dataset.ratingTab === state.ratingPromptActiveTab));
  });
  const submit = root.querySelector("[data-rating-submit]");
  submit.disabled = !rateable;
  if (state.ratingPendingKeys.has(ratingSubmissionKey(item))) submit.setAttribute("aria-busy", "true");
  else submit.removeAttribute("aria-busy");
  root.querySelectorAll("[data-rating-score]").forEach(button => { button.disabled = !rateable; });
  renderRatingStars();
}

function renderRatingPromptContent() {
  const root = state.ratingPromptElement;
  if (!root) {
    return;
  }
  const activeItem = activeRatingPromptItem() || {};
  state.ratingPromptItem = activeItem;
  state.ratingPromptBvid = String(activeItem?.bvid || "").trim();

  root.querySelectorAll("[data-rating-tab]").forEach((button) => {
    const tab = button.dataset.ratingTab;
    button.disabled = !state.ratingPromptItems?.[tab]?.bvid;
    button.classList.toggle("active", tab === state.ratingPromptActiveTab);
    button.setAttribute("aria-selected", tab === state.ratingPromptActiveTab ? "true" : "false");
  });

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
    image.src = coverUrl;
    image.alt = "";
    image.loading = "lazy";
    image.referrerPolicy = "no-referrer";
    cover.appendChild(image);
  } else {
    const placeholder = document.createElement("div");
    placeholder.className = "rating-cover rating-cover-empty";
    cover.appendChild(placeholder);
  }
  const copy = document.createElement("div");
  copy.className = "song-detail-facts";
  const title = document.createElement("h2");
  title.className = "song-detail-title rating-title";
  title.dataset.i18n = "rating.title";
  title.textContent = t("rating.title");
  const owner = document.createElement("p");
  owner.className = "rating-owner";
  window.BilikaraSongDetail.renderOwnerLabel(owner, activeItem, ownerName, state.followBrowseData?.owners, t);
  copy.append(owner);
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
  content.replaceChildren(title, media);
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
  if (!state.ratingPromptElement || !state.ratingPromptItems?.[tab]?.bvid) {
    return;
  }
  state.ratingPromptActiveTab = tab;
  state.ratingPromptItemId = ratingSubmissionPlayId(state.ratingPromptItems[tab]);
  state.ratingPromptScore = savedSongRatingScore(state.ratingPromptItems[tab]);
  state.ratingPromptScoreDirty = false;
  state.ratingPromptSubmissionKey = ratingSubmissionKey(state.ratingPromptItems[tab]);
  renderRatingPromptContent();
}

function closeRatingPrompt({ submit = false, trigger = null } = {}) {
  const root = state.ratingPromptElement;
  if (!root) {
    return;
  }
  const item = state.data?.current_item;
  const bvid = state.ratingPromptBvid;
  const shouldSubmit = submit && !state.ratingPromptSubmitted && bvid && isItemRateable(activeRatingPromptItem());
  state.ratingPromptSubmitted = true;
  const promptItem = activeRatingPromptItem();
  root.classList.add("closing");
  root.setAttribute("inert", "");
  root.querySelector('[role="dialog"]')?.setAttribute("aria-modal", "false");
  const animation = root.querySelector(".rating-card")?.getAnimations()
    .find((entry) => entry.animationName === "scale-to-center-card");
  if (animation) animation.finished.catch(() => {}).then(() => root.remove());
  else root.remove();
  state.ratingPromptElement = null;
  state.ratingPromptItem = null;
  state.ratingPromptItems = null;
  state.ratingPromptActiveTab = "current";
  state.ratingPromptItemId = "";
  state.ratingPromptBvid = "";
  state.ratingPromptSubmissionKey = "";
  const opener = state.ratingPromptOpener;
  state.ratingPromptOpener = null;

  if (shouldSubmit) {
    submitSongRating({ ...(promptItem || item), bvid }, state.ratingPromptScore, trigger);
  }
  if (opener?.isConnected) {
    opener.focus({ preventScroll: true });
  }
}

function setRatingOptOut(enabled) {
  state.ratingOptOut = Boolean(enabled);
}

function openRatingPrompt(item, { manual = false } = {}) {
  const playId = String(item?.id || "").trim();
  if (!manual && (state.ratingOptOut || state.ratingPromptSeenPlayIds.has(playId))) {
    return;
  }
  if (fullscreenElement()) {
    return;
  }
  const promptItems = ratingPromptItemsForItem(item);
  const currentRateable = isItemRateable(promptItems.current, true);
  const previousRateable = isItemRateable(promptItems.previous, false);
  if (!manual && (!currentRateable && !previousRateable)) return;
  closeRatingPrompt({ submit: false });
  const tab = manual
    ? (promptItems.current ? "current" : "previous")
    : (currentRateable || !promptItems.previous ? "current" : "previous");
  const activeItem = promptItems[tab] || {};
  state.ratingPromptItemId = ratingSubmissionPlayId(activeItem);
  state.ratingPromptItems = promptItems;
  state.ratingPromptActiveTab = tab;
  state.ratingPromptItem = activeItem;
  state.ratingPromptBvid = activeItem.bvid;
  state.ratingPromptScore = savedSongRatingScore(activeItem);
  state.ratingPromptScoreDirty = false;
  state.ratingPromptSubmissionKey = ratingSubmissionKey(activeItem);
  state.ratingPromptSubmitted = false;
  state.ratingPromptOpener = document.activeElement;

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

  const content = document.createElement("div");
  content.dataset.ratingContent = "";

  const stars = document.createElement("div");
  stars.className = "rating-stars";
  stars.setAttribute("role", "radiogroup");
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
  const doneButton = document.createElement("button");
  doneButton.type = "button";
  doneButton.className = "next-button";
  doneButton.dataset.ratingSubmit = "";
  doneButton.dataset.i18n = "rating.done";
  doneButton.textContent = t("rating.done");
  const addUpButton = document.createElement("button");
  addUpButton.type = "button";
  addUpButton.className = "toolbar-button";
  addUpButton.dataset.ratingAddUp = "";
  addUpButton.textContent = t("rating.addUp");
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
  currentTab.disabled = !currentRateable;
  currentTab.dataset.ratingTab = "current";
  currentTab.setAttribute("role", "tab");
  currentTab.dataset.i18n = "rating.currentTab";
  currentTab.textContent = t("rating.currentTab");
  tabs.append(previousTab, currentTab);

  const message = document.createElement("p");
  message.className = "rating-message";
  message.dataset.ratingMessage = "";
  const body = document.createElement("div");
  body.className = "rating-body";
  body.append(content, stars, actions, tabs, message);
  card.append(closeButton, body);
  root.append(backdrop, card);
  document.body.appendChild(root);
  state.ratingPromptElement = root;
  renderRatingPromptContent();
}

function maybeShowRatingPromptForProgress(item, currentTime, duration) {
  return;
}

function handleRatingCurrentItemChange(currentItem) {
  refreshOpenRatingPrompt(currentItem);
}

function handleRequesterSelectionChange() {
  render();
}

const hevcCanPlayTypes = [
  'video/mp4; codecs="hvc1.1.6.L93.B0"',
  'video/mp4; codecs="hev1.1.6.L93.B0"',
  'video/mp4; codecs="hvc1"',
  'video/mp4; codecs="hev1"',
];

const avcPlaybackLevels = [
  { name: "High@L5.2", codec: 'video/mp4; codecs="avc1.640034"', maxAvcQualityIndex: 0 },
  { name: "High@L5.1", codec: 'video/mp4; codecs="avc1.640033"', maxAvcQualityIndex: 0 },
  { name: "High@L5.0", codec: 'video/mp4; codecs="avc1.640032"', maxAvcQualityIndex: 1 },
  { name: "High@L4.2", codec: 'video/mp4; codecs="avc1.64002A"', maxAvcQualityIndex: 1 },
  { name: "High@L4.1", codec: 'video/mp4; codecs="avc1.640029"', maxAvcQualityIndex: 2 },
  { name: "Main@L4.1", codec: 'video/mp4; codecs="avc1.4D0029"', maxAvcQualityIndex: 2 },
  { name: "High@L4.0", codec: 'video/mp4; codecs="avc1.640028"', maxAvcQualityIndex: 3 },
  { name: "Main@L4.0", codec: 'video/mp4; codecs="avc1.4D0028"', maxAvcQualityIndex: 3 },
  { name: "High@L3.2", codec: 'video/mp4; codecs="avc1.640020"', maxAvcQualityIndex: 3 },
  { name: "Main@L3.2", codec: 'video/mp4; codecs="avc1.4D0020"', maxAvcQualityIndex: 3 },
  { name: "High@L3.1", codec: 'video/mp4; codecs="avc1.64001F"', maxAvcQualityIndex: 4 },
  { name: "Main@L3.1", codec: 'video/mp4; codecs="avc1.4D001F"', maxAvcQualityIndex: 4 },
  { name: "Main@L3.0", codec: 'video/mp4; codecs="avc1.4D001E"', maxAvcQualityIndex: 5 },
  { name: "Baseline@L3.0", codec: 'video/mp4; codecs="avc1.42E01E"', maxAvcQualityIndex: 5 },
  { name: "Main@L2.1", codec: 'video/mp4; codecs="avc1.4D0015"', maxAvcQualityIndex: 6 },
  { name: "Baseline@L2.1", codec: 'video/mp4; codecs="avc1.42E015"', maxAvcQualityIndex: 6 },
];

function isSupportedCanPlayTypeResult(result) {
  return result === "probably" || result === "maybe";
}

function detectMediaCapabilities() {
  const video = document.createElement("video");
  const canPlayType = {};
  let hevcSupported = false;
  for (const mimeType of hevcCanPlayTypes) {
    const result = typeof video.canPlayType === "function"
      ? video.canPlayType(mimeType)
      : "";
    canPlayType[mimeType] = result;
    if (isSupportedCanPlayTypeResult(result)) {
      hevcSupported = true;
    }
  }
  let supportedAvcLevel = null;
  const avcLevels = avcPlaybackLevels.map((level) => {
    const result = typeof video.canPlayType === "function"
      ? video.canPlayType(level.codec)
      : "";
    canPlayType[level.codec] = result;
    const supported = isSupportedCanPlayTypeResult(result);
    if (!supportedAvcLevel && supported) {
      supportedAvcLevel = level;
    }
    return {
      name: level.name,
      codec: level.codec,
      can_play_type: result,
      max_avc_quality_index: level.maxAvcQualityIndex,
    };
  });
  const assumeHighestAvcLevel = !supportedAvcLevel
    && avcLevels.length > 0
    && avcLevels.every((level) => !level.can_play_type);
  const effectiveAvcLevel = supportedAvcLevel || (assumeHighestAvcLevel ? avcPlaybackLevels[0] : null);
  return {
    hevc_supported: hevcSupported,
    avc_supported: Boolean(effectiveAvcLevel),
    max_avc_quality_index: effectiveAvcLevel ? effectiveAvcLevel.maxAvcQualityIndex : 6,
    avc_levels: avcLevels,
    can_play_type: canPlayType,
    user_agent: window.navigator?.userAgent || "",
    platform: window.navigator?.platform || "",
  };
}

async function reportMediaCapabilities() {
  const capabilities = detectMediaCapabilities();
  const signature = JSON.stringify(capabilities);
  if (state.mediaCapabilitiesReported && state.mediaCapabilitiesSignature === signature) {
    return;
  }
  await apiPost("/api/client/media-capabilities", capabilities);
  state.mediaCapabilitiesReported = true;
  state.mediaCapabilitiesSignature = signature;
}

async function fetchState({signal = null} = {}) {
  const previousOffsetMs = currentAvOffsetMs();
  const previousData = state.data;
  const sequence = ++state.remoteAccessRequestSequence;
  const controller = new AbortController();
  const abort=()=>controller.abort();
  signal?.addEventListener('abort',abort,{once:true});if(signal?.aborted)abort();
  const timeout = setTimeout(() => controller.abort(), 10_000);
  let response, payload;
  try {
    response = await fetchHostApi("/api/state", {
      headers: clientHeaders(), signal: controller.signal,
    });
    payload = await parseApiResponse(response, "/api/state");
    if (!response.ok || !payload.ok || !validatedHostSnapshotIdentity(payload.data)) {
      throw new Error(localizedApiMessage(payload.error) || t("error.stateFailed"));
    }
  } catch (error) {
    const kind = response && !response.ok ? "http"
      : response ? "invalid"
      : ["TimeoutError", "AbortError"].includes(error.name) ? "timeout" : "network";
    if(!signal?.aborted)updateRemoteAccessFailure({ kind, status: response?.status }, sequence);
    throw error;
  } finally {
    clearTimeout(timeout);
    signal?.removeEventListener('abort',abort);
  }
  updateRemoteAccessFailure(null, sequence);
  if (!acceptHostStateSnapshot(payload.data)) {
    if (state.hasValidStateResponse) scheduleStartupAppUpdateCheck();
    return false;
  }
  state.hasValidStateResponse = true;
  window.BilikaraAnnouncements?.sync();
  scheduleStartupAppUpdateCheck();

  syncLocalPlayerSettingsFromSnapshot(state.data?.player_settings);
  if (!state.localPreferencesHydrated) {
    // The Rust checkpoint is authoritative after startup. Browser preferences
    // are a defensive display cache and must never overwrite a restored room.
    state.localPreferencesHydrated = true;
  }
  scheduleFavlistBrowseReloadFromState(previousData, state.data);
  const renderSignature = renderSignatureForData(state.data);
  if (renderSignature !== state.lastPollRenderSignature) {
    state.lastPollRenderSignature = renderSignature;
    if (signal && state.performanceRecording) state.performanceRecording.render(render);
    else render();
  }
  resyncMountedLocalPlayerIfOffsetChanged(previousOffsetMs);
  return true;
}

function renderSignatureForData(data) {
  if (!data) {
    return "";
  }
  // Transport revisions advance with playback observations, too. They guard
  // snapshot acceptance, but are not visual changes to the Host workspace.
  const {
    player_status: _playerStatus,
    state_revision: _stateRevision,
    revision: _revision,
    updated_at: _updatedAt,
    ...renderedData
  } = data;
  return JSON.stringify(renderedData);
}

function hasDownloadingItems(data) {
  if (!data) {
    return false;
  }
  const items = [
    data.current_item,
    ...(Array.isArray(data.playlist) ? data.playlist : []),
  ];
  return items.some((item) => item?.cache_status === "downloading");
}

async function searchGatchaCache(query, {offset = 0, limit = 80} = {}) {
  const normalizedQuery = String(query || "").trim();
  const response = await fetchHostApi(`/api/gatcha/search?q=${encodeURIComponent(normalizedQuery)}&offset=${offset}&limit=${limit}`, {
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
  const response = await fetchHostApi(`/api/catalog/search?${params.toString()}`, {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("error.sharedSearchFailed"));
  }
  return {...payload.data, items: Array.isArray(payload.data?.items) ? payload.data.items : []};
}


async function fetchD1Browse({ kind = "name", letter = "", query = "", tag = "", locale = "", offset = 0, limit = 100 } = {}) {
  const params = new URLSearchParams();
  params.set("kind", kind === "artist" ? "artist" : "name");
  params.set("limit", String(limit));
  if (offset) params.set("offset", String(offset));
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
  const response = await fetchHostApi(`/api/d1/browse?${params.toString()}`, {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("error.sharedSearchFailed"));
  }
  return payload.data || { kind, letter: normalizedLetter, query: normalizedQuery, tag: normalizedTag, tags: [], items: [] };
}

async function fetchPendingReviewItems(keys) {
  return apiPost("/api/admin-review/pending", {
    BILIKARA_ADMIN_SECRET: state.bilikaraSecret,
    limit: 20,
    ...(keys ? {keys} : {}),
  });
}

async function approvePendingReviewItems(bvids) {
  return apiPost("/api/admin-review/approve", {
    BILIKARA_ADMIN_SECRET: state.bilikaraSecret,
    bvids: Array.isArray(bvids) ? bvids : [],
    refresh:false,
    limit: 20,
  });
}

async function fetchBlacklistItems({ query = "", offset = 0, limit = 20 } = {}) {
  return apiPost("/api/admin-blacklist/list", {
    BILIKARA_ADMIN_SECRET: state.bilikaraSecret,
    query: String(query || "").trim(),
    offset: Math.max(0, Number(offset) || 0),
    limit: Math.max(1, Number(limit) || 20),
  });
}

async function restoreBlacklistItem(bvid, restoreVideo = false) {
  return apiPost("/api/admin-blacklist/restore", {
    bvid: String(bvid || "").trim(),
    BILIKARA_ADMIN_SECRET: state.bilikaraSecret,
    restore_video: Boolean(restoreVideo),
    restored_by: selectedRequesterName() || developerModeRequesterName,
  });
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
  const response = await fetchHostApi(`/api/d1/category-browse?${params.toString()}`, {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("error.sharedSearchFailed"));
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

async function fetchGatchaBrowse(uid = "", query = "", page = null) {
  const params = new URLSearchParams();
  const normalizedUid = String(uid || "").trim();
  const normalizedQuery = String(query || "").trim();
  if (normalizedUid) {
    params.set("uid", normalizedUid);
  }
  if (normalizedQuery) {
    params.set("q", normalizedQuery);
  }
  if (page) { params.set("offset", String(page.offset)); params.set("limit", String(page.limit)); }
  const queryString = params.toString();
  const response = await fetchHostApi(`/api/gatcha/browse${queryString ? `?${queryString}` : ""}`, {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("error.browseFailed"));
  }
  return payload.data || { owners: [], items: [] };
}

async function fetchGatchaFavlistBrowse(folderId = "", query = "", page = null) {
  const params = new URLSearchParams();
  const normalizedFolderId = String(folderId || "").trim();
  const normalizedQuery = String(query || "").trim();
  if (normalizedFolderId) {
    params.set("folder_id", normalizedFolderId);
  }
  if (normalizedQuery) {
    params.set("q", normalizedQuery);
  }
  if (page) { params.set("offset", String(page.offset)); params.set("limit", String(page.limit)); }
  const queryString = params.toString();
  const response = await fetchHostApi(`/api/gatcha/favlist/browse${queryString ? `?${queryString}` : ""}`, {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("error.browseFailed"));
  }
  return payload.data || { folders: [], items: [] };
}

async function fetchPoolConfig(requester = selectedRequesterName()) {
  const response = await fetchHostApi(`/api/gatcha/pool-config?${new URLSearchParams({ requester_name: requester })}`, {
    cache: "no-store",
    headers: clientHeaders(),
  });
  const payload = await response.json();
  if (!response.ok || !payload.ok) {
    throw new Error(localizedApiMessage(payload.error) || t("gatcha.poolLoadFailed"));
  }
  return payload.data || {};
}

async function savePoolConfig(payload, requester = selectedRequesterName()) {
  return apiPost("/api/gatcha/pool-config", { ...payload, requester_name: requester });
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

function gatchaUidResultMessage(result, fallbackUid = "") {
  if (result?.queued) return t(result.duplicate ? "gatcha.sourceAlreadyQueued" : "gatcha.sourceQueued");
  const cache = result?.cache || {};
  const addedCount = Number(cache.added_count || 0);
  const totalCount = Number(cache.total_count || 0);
  const resultKey = cache.mode === "incremental" ? "gatcha.uidResultLatest" : "gatcha.uidResultAll";
  const ownerLabel = result?.name
    ? t("owner.upOwner", { name: result.name })
    : t("owner.uid", { uid: result?.uid || fallbackUid });
  const listAction = result?.added ? t("gatcha.addedToFollow") : t("gatcha.alreadyFollowed");
  return t(resultKey, {
    owner: ownerLabel,
    action: listAction,
    added: addedCount,
    total: totalCount,
  });
}

async function confirmGatchaUidAdd(intent) {
  closeConfirm();
  const messageTarget = intent.messageTarget || "gatcha";
  if (gatchaSourceBusy()) {
    setGatchaUidFlowMessage(messageTarget, gatchaTaskBusyMessage(), true);
    renderGatchaUidFace();
    return;
  }
  state.gatchaUidSaving = true;
  renderGatchaUidFace();
  setGatchaUidFlowLoadingMessage(messageTarget, t("gatcha.pullingOwnerItems", { name: intent.name || intent.uid }));
  window.BilikaraSourceStatus?.rememberSource({ uid: intent.uid, title: intent.name });
  try {
    const result = await addGatchaUid(intent.uid);
    setGatchaUidFlowMessage(messageTarget, gatchaUidResultMessage(result, intent.uid));
    clearGatchaUidFlowInput(intent.clearInputId || "modal-follow-uid-input");
    await refreshFollowBrowseAfterGatchaUidAdd(result?.uid || intent.uid);
  } catch (error) {
    setGatchaUidFlowMessage(messageTarget, error.message, true);
  } finally {
    state.gatchaUidSaving = false;
    renderGatchaUidFace();
  }
}

function setDeveloperMode(enabled) {
  state.developerMode = Boolean(enabled);
  syncHostSearchCounts();
  if (!state.developerMode) {
    closeExpandedRequestWorkspace({ restoreFocus: false });
    closeDeveloperTagResetModal({ restoreFocus: false });
    state.bilikaraSecret = "";
    state.pendingReviewItems = [];
    state.pendingReviewTotal = 0;
    state.pendingReviewExportCount = 0;
    state.pendingReviewLoaded = false;
    state.pendingReviewApproving = false;
    state.pendingReviewLoading = false;
    state.pendingReviewAttempted = false;
    state.pendingReviewPages = [];
    state.pendingReviewPage = 0;
    state.pendingReviewPageTarget = null;
    state.pendingReviewSeq += 1;
    state.pendingReviewApproval = null;
    state.pendingReviewMessage = "";
    state.pendingReviewError = "";
    state.blacklistItems = [];
    state.blacklistTotal = 0;
    state.blacklistOffset = 0;
    state.blacklistHasMore = false;
    state.blacklistQuery = "";
    state.blacklistLoaded = false;
    state.blacklistLoading = false;
    state.blacklistSeq += 1;
    state.blacklistMessage = "";
    state.blacklistError = "";
    state.maintenanceJobRunning = "";
    state.maintenanceJobMessage = "";
    state.maintenanceJobError = "";
    state.catalogAdvancedTool = "";
    elements.catalogAdvancedMenu?.removeAttribute("open");
    if (state.requestSubview === "discover") {
      syncDiscoverModeSelection();
    }
  }
  document.body?.classList.toggle("developer-mode", state.developerMode);
  elements.appShell?.classList.toggle("developer-mode", state.developerMode);
  elements.developerModeTrigger?.classList.toggle("active", state.developerMode);
  elements.developerModeTrigger?.setAttribute("aria-pressed", String(state.developerMode));
}

function openBilikaraSecretModal() {
  if (state.developerMode) {
    return;
  }
  if (selectedRequesterName() !== developerModeRequesterName) {
    openExternalUrl(projectUrl);
    return;
  }
  if (elements.bilikaraSecretInput) {
    elements.bilikaraSecretInput.value = "";
  }
  if (elements.bilikaraSecretMessage) {
    elements.bilikaraSecretMessage.textContent = "";
    elements.bilikaraSecretMessage.classList.remove("is-error");
  }
  state.bilikaraSecretOpener = document.activeElement;
  elements.bilikaraSecretModal?.classList.remove("hidden");
  window.setTimeout(() => elements.bilikaraSecretInput?.focus(), 0);
}

function closeBilikaraSecretModal({ restoreFocus = true } = {}) {
  if (state.bilikaraSecretVerifying) {
    return;
  }
  elements.bilikaraSecretModal?.classList.add("hidden");
  if (elements.bilikaraSecretInput) {
    elements.bilikaraSecretInput.value = "";
  }
  if (elements.bilikaraSecretMessage) {
    elements.bilikaraSecretMessage.textContent = "";
    elements.bilikaraSecretMessage.classList.remove("is-error");
  }
  const opener = state.bilikaraSecretOpener;
  state.bilikaraSecretOpener = null;
  if (restoreFocus && opener?.isConnected) {
    opener.focus({ preventScroll: true });
  }
}

async function verifyBilikaraSecret() {
  if (state.bilikaraSecretVerifying) {
    return;
  }
  if (selectedRequesterName() !== developerModeRequesterName) {
    openExternalUrl(projectUrl);
    return;
  }
  const bilikaraSecret = String(elements.bilikaraSecretInput?.value || "").trim();
  if (!bilikaraSecret) {
    if (elements.bilikaraSecretMessage) {
      elements.bilikaraSecretMessage.textContent = t("secret.prompt");
      elements.bilikaraSecretMessage.classList.add("is-error");
    }
    return;
  }
  state.bilikaraSecretVerifying = true;
  if (elements.bilikaraSecretConfirm) {
    elements.bilikaraSecretConfirm.disabled = true;
  }
  if (elements.bilikaraSecretMessage) {
    elements.bilikaraSecretMessage.textContent = t("secret.busy");
    elements.bilikaraSecretMessage.classList.remove("is-error");
  }
  try {
    await apiPost("/api/bilikara-secret/verify", { BILIKARA_ADMIN_SECRET: bilikaraSecret });
    state.bilikaraSecret = bilikaraSecret;
    setDeveloperMode(true);
    state.bilikaraSecretVerifying = false;
    closeBilikaraSecretModal();
  } catch {
    if (elements.bilikaraSecretMessage) {
      elements.bilikaraSecretMessage.textContent = t("secret.failed");
      elements.bilikaraSecretMessage.classList.add("is-error");
    }
  } finally {
    state.bilikaraSecretVerifying = false;
    if (elements.bilikaraSecretConfirm) {
      elements.bilikaraSecretConfirm.disabled = false;
    }
  }
}
function closeDeveloperTagResetModal({ restoreFocus = true } = {}) {
  if (state.developerTagResetSaving) {
    return;
  }
  state.developerTagResetItem = null;
  state.developerTagResetAction = "";
  elements.developerTagResetModal?.classList.add("hidden");
  if (elements.developerTagResetFields) {
    elements.developerTagResetFields.innerHTML = "";
  }
  elements.developerTagResetDeleteMid?.classList.add("hidden");
  const opener = state.developerTagResetOpener;
  state.developerTagResetOpener = null;
  if (restoreFocus && opener?.isConnected) {
    opener.focus({ preventScroll: true });
  }
}

function renderDeveloperActionFields(fields) {
  if (!elements.developerTagResetFields) {
    return;
  }
  elements.developerTagResetFields.innerHTML = "";
  Object.entries(fields || {}).forEach(([key, rawValue]) => {
    const row = document.createElement("div");
    row.className = "developer-tag-reset-field";
    const name = document.createElement("span");
    name.className = "developer-tag-reset-field-name";
    name.textContent = key;
    const value = document.createElement("span");
    value.className = "developer-tag-reset-field-value";
    value.textContent = String(rawValue ?? "") || t("developer.empty");
    row.append(name, value);
    elements.developerTagResetFields.appendChild(row);
  });
}

function openDeveloperTagResetModal(snapshot, action = "reset-tags") {
  if (!state.developerMode || state.developerTagResetSaving || (!snapshot?.bvid && !snapshot?.items?.length)) {
    return;
  }
  state.developerTagResetOpener = document.activeElement;
  state.developerTagResetItem = snapshot;
  state.developerTagResetAction = action;
  elements.developerTagResetError.hidden = true;
  renderDeveloperTagResetModal();
  elements.developerTagResetModal?.classList.remove("hidden");
  elements.developerTagResetConfirm?.focus({ preventScroll: true });
}

function renderDeveloperTagResetModal() {
  const snapshot = state.developerTagResetItem;
  if (!snapshot) return;
  const action = state.developerTagResetAction;
  const isDelete = action === "delete-entry";
  const isReject = action === "reject-entry";
  const isRejectPage = action === "reject-page";
  const isBlacklistRelease = action === "blacklist-release";
  const isBlacklistRestore = action === "blacklist-release-restore";
  if (elements.developerTagResetTitle) {
    elements.developerTagResetTitle.textContent = isRejectPage ? t("search.reviewRejectPage") : isReject
      ? t("developer.reject")
      : isBlacklistRestore
        ? t("search.blacklistReleaseRestore")
        : isBlacklistRelease
          ? t("search.blacklistRelease")
          : isDelete
            ? t("developer.delete")
            : t("developer.reset");
  }
  if (elements.developerTagResetText) {
    const title = snapshot.title ? t("developer.entryTitle", { title: snapshot.title }) : t("developer.item");
    elements.developerTagResetText.textContent = isRejectPage
      ? t("search.reviewRejectPageConfirm", { count: snapshot.items.length }) : isReject
      ? t("developer.rejectPrompt", { title, bvid: snapshot.bvid })
      : isBlacklistRestore
        ? t("developer.restorePrompt", { title, bvid: snapshot.bvid })
        : isBlacklistRelease
          ? t("developer.releasePrompt", { title, bvid: snapshot.bvid })
          : isDelete
            ? t("developer.deletePrompt", { title, bvid: snapshot.bvid })
            : t("developer.resetPrompt", { title, bvid: snapshot.bvid });
  }
  renderDeveloperActionFields(isRejectPage
    ? Object.fromEntries(snapshot.items.map(item => [item.bvid, item.title])) : snapshot.fields);
  if (elements.developerTagResetNote) {
    elements.developerTagResetNote.textContent = isRejectPage ? t("search.reviewRejectPageNote") : isReject
      ? t("developer.rejectNote")
      : isBlacklistRestore
        ? t("developer.restoreNote")
        : isBlacklistRelease
          ? t("developer.releaseNote")
          : isDelete
            ? t("developer.deleteNote")
            : t("developer.resetNote");
  }
  if (elements.developerTagResetConfirm) {
    elements.developerTagResetConfirm.disabled = false;
    elements.developerTagResetConfirm.textContent = isRejectPage ? t("search.reviewRejectConfirm") : isReject
      ? t("developer.confirmReject")
      : isBlacklistRestore
        ? t("search.blacklistReleaseRestore")
        : isBlacklistRelease
          ? t("search.blacklistRelease")
          : isDelete
            ? t("developer.confirmDelete")
            : t("developer.confirmReset");
    elements.developerTagResetConfirm.classList.toggle("danger-button", isDelete || isReject || isRejectPage);
  }
  if (elements.developerTagResetDeleteMid) {
    const mid = String(snapshot.fields?.mid || "").trim();
    elements.developerTagResetDeleteMid.classList.toggle("hidden", !isDelete || !mid);
    elements.developerTagResetDeleteMid.disabled = false;
    elements.developerTagResetDeleteMid.textContent = mid
      ? t("developer.blockMid", { mid })
      : t("developer.blockByMid");
  }
}

function parseDeveloperActionButton(button) {
  try {
    const snapshot = JSON.parse(String(button?.dataset?.item || "{}"));
    if (!snapshot || typeof snapshot !== "object") {
      return null;
    }
    return snapshot;
  } catch {
    return null;
  }
}

function handleDeveloperTagResetButtonClick(event) {
  const button = event.target.closest("button[data-dev-action]");
  if (!button || !elements.requestWorkspace?.contains(button)) {
    return;
  }
  event.preventDefault();
  event.stopPropagation();
  const review = button.closest("[data-pending-review-view]");
  if (button.disabled || (review && state.pendingReviewApproval)) return;
  if (button.dataset.devAction === "approve-entry") {
    if (review) void approvePendingReviewEntry(button, event.detail === 0 && button === document.activeElement);
    return;
  }
  const snapshot = parseDeveloperActionButton(button);
  if (snapshot) {
    let action = String(button.dataset.devAction || "reset-tags");
    if (
      action === "delete-entry"
      && button.closest("[data-pending-review-view]")
      && state.pendingReviewItems.some((item) => searchResultBvid(item) === snapshot.bvid)
    ) {
      action = "reject-entry";
    }
    openDeveloperTagResetModal(snapshot, action);
  }
}

async function deleteDeveloperD1Entry(snapshot) {
  await apiPost("/api/admin-video/delete", {
    bvid: snapshot.bvid,
    BILIKARA_ADMIN_SECRET: state.bilikaraSecret,
  });
  removePendingReviewItem(snapshot.bvid);
  setAppMessage(t("developer.deleted", { bvid: snapshot.bvid }));
}

async function rejectPendingReviewEntry(snapshot, { notify = true } = {}) {
  const result = await apiPost("/api/admin-review/reject", {
    bvid: snapshot.bvid,
    record: snapshot.fields,
    rejected_by: selectedRequesterName() || developerModeRequesterName,
    BILIKARA_ADMIN_SECRET: state.bilikaraSecret,
  });
  removePendingReviewItem(snapshot.bvid);
  const skipped = result?.found === false || result?.deleted === false;
  if (notify) setAppMessage(t(skipped ? "search.reviewAlreadyHandled" : "developer.rejected", { bvid: snapshot.bvid }));
  return skipped;
}

function openPendingReviewRejectModal() {
  if (!state.developerMode || !state.bilikaraSecret || state.pendingReviewLoading
    || state.pendingReviewApproving || state.pendingReviewApproval || state.developerTagResetSaving) return;
  const items = [...new Map(state.pendingReviewItems.map(item => {
    const snapshot = developerDeleteSnapshot(item);
    return [snapshot.bvid, snapshot];
  }).filter(([bvid]) => bvid)).values()];
  if (items.length) openDeveloperTagResetModal({ items }, "reject-page");
}

async function rejectPendingReviewPage(snapshot) {
  let skipped = 0;
  const count = snapshot.items.length;
  // The confirmed snapshot is the whole scope. Never append the next page.
  while (snapshot.items.length) {
    if (!state.developerMode || !state.bilikaraSecret) throw new Error(t("search.reviewNeedDeveloper"));
    if (await rejectPendingReviewEntry(snapshot.items[0], { notify:false })) skipped++;
    snapshot.items.shift();
  }
  setAppMessage(t("search.reviewRejected", { count:count - skipped, skipped }));
}

async function restoreDeveloperBlacklistEntry(snapshot, restoreVideo) {
  await restoreBlacklistItem(snapshot.bvid, restoreVideo);
  const nextOffset = state.blacklistItems.length <= 1 && state.blacklistOffset > 0
    ? Math.max(0, state.blacklistOffset - state.blacklistLimit)
    : state.blacklistOffset;
  await loadBlacklistItems({ force: true, offset: nextOffset });
  state.blacklistMessage = t(restoreVideo ? "search.blacklistRestored" : "search.blacklistReleased", {
    bvid: snapshot.bvid,
  });
  renderBlacklistView();
}

async function deleteDeveloperD1EntriesByMid(snapshot) {
  const mid = String(snapshot.fields?.mid || "").trim();
  if (!mid) {
    throw new Error(t("developer.missingMid"));
  }
  const result = await apiPost("/api/admin-video/delete-mid", {
    mid,
    BILIKARA_ADMIN_SECRET: state.bilikaraSecret,
  });
  if (Array.isArray(state.pendingReviewItems) && mid) {
    const previousCount = state.pendingReviewItems.length;
    state.pendingReviewItems = state.pendingReviewItems.filter((item) => String(item?.mid || "").trim() !== mid);
    const removedCount = previousCount - state.pendingReviewItems.length;
    state.pendingReviewTotal = Math.max(0, Number(state.pendingReviewTotal || 0) - removedCount);
    for (const [index, page] of (state.pendingReviewPages || []).entries()) {
      if (index === state.pendingReviewPage || !page.items) continue;
      const kept = page.items.filter(item => String(item.mid || "").trim() !== mid);
      state.pendingReviewTotal -= page.items.length - kept.length;
      page.items = kept;
    }
    if (elements.catalogAdvancedContent?.querySelector("[data-pending-review-view]")) {
      renderPendingReviewView();
    }
  }
  const deleted = Number(result?.deleted_count ?? result?.changed ?? 0);
  setAppMessage(t("developer.deletedByMid", { mid, deleted }));
}

async function resetDeveloperTagFields(snapshot) {
  await apiPost("/api/admin-tags/reset", {
    bvid: snapshot.bvid,
    BILIKARA_ADMIN_SECRET: state.bilikaraSecret,
  });
  setAppMessage(t("developer.didReset", { bvid: snapshot.bvid }));
}

async function confirmDeveloperAction() {
  if (state.developerTagResetSaving) {
    return;
  }
  const snapshot = state.developerTagResetItem;
  const action = state.developerTagResetAction || "reset-tags";
  if (!state.developerMode || !state.bilikaraSecret || !(action === "reject-page" ? snapshot?.items?.length : snapshot?.bvid)) {
    closeDeveloperTagResetModal();
    return;
  }
  state.developerTagResetSaving = true;
  elements.developerTagResetError.hidden = true;
  const confirmLabel = elements.developerTagResetConfirm?.textContent;
  const previousDisabled = elements.developerTagResetConfirm?.disabled;
  if (elements.developerTagResetConfirm) {
    elements.developerTagResetConfirm.disabled = true;
    elements.developerTagResetConfirm.setAttribute("aria-busy", "true");
    elements.developerTagResetConfirm.textContent = t("search.reviewApproving");
  }
  if (elements.developerTagResetDeleteMid) {
    elements.developerTagResetDeleteMid.disabled = true;
  }
  renderPendingReviewView();
  try {
    if (action === "reject-page") {
      await rejectPendingReviewPage(snapshot);
    } else if (action === "delete-entry") {
      await deleteDeveloperD1Entry(snapshot);
    } else if (action === "reject-entry") {
      await rejectPendingReviewEntry(snapshot);
    } else if (action === "blacklist-release" || action === "blacklist-release-restore") {
      await restoreDeveloperBlacklistEntry(snapshot, action === "blacklist-release-restore");
    } else {
      await resetDeveloperTagFields(snapshot);
    }
    state.developerTagResetSaving = false;
    closeDeveloperTagResetModal();
  } catch (error) {
    const fallbackMessage = action === "delete-entry"
      ? t("developer.deleteFailed")
      : action === "reject-entry" || action === "reject-page"
        ? t("developer.blockFailed")
        : action === "blacklist-release" || action === "blacklist-release-restore"
          ? t("developer.releaseFailed")
          : t("developer.resetFailed");
    setAppMessage(error?.message || fallbackMessage, true);
    elements.developerTagResetError.textContent = error?.message || fallbackMessage;
    elements.developerTagResetError.hidden = false;
  } finally {
    state.developerTagResetSaving = false;
    if (elements.developerTagResetConfirm) {
      elements.developerTagResetConfirm.disabled = previousDisabled;
      elements.developerTagResetConfirm.removeAttribute("aria-busy");
      elements.developerTagResetConfirm.textContent = confirmLabel;
    }
    if (elements.developerTagResetDeleteMid) {
      elements.developerTagResetDeleteMid.disabled = false;
    }
    if (state.developerTagResetItem) renderDeveloperTagResetModal();
    renderPendingReviewView();
  }
}

function hideSearchResults() {
  hideAndroidBrowsePages(elements.searchResults);
  elements.searchResults.innerHTML = "";
  elements.searchResults.classList.add("hidden");
}

function hideSharedSearchResults() {
  hideAndroidBrowsePages(elements.sharedSearchResults);
  if (!elements.sharedSearchResults) {
    return;
  }
  elements.sharedSearchResults.innerHTML = "";
  elements.sharedSearchResults.classList.add("hidden");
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

function searchResultBvid(item) {
  const direct = String(item?.bvid || "").trim();
  if (direct) {
    return direct;
  }
  const source = String(item?.url || item?.resolved_url || item?.original_url || "").trim();
  const match = source.match(/BV[0-9A-Za-z]{10}/);
  return match ? match[0] : "";
}

function developerTagResetSnapshot(item) {
  const snapshot = {
    bvid: searchResultBvid(item),
    title: String(item?.title || "").trim(),
    fields: {},
  };
  developerTagResetFieldKeys.forEach((key) => {
    snapshot.fields[key] = String(item?.[key] ?? "").trim();
  });
  return snapshot;
}

async function confirmDeveloperDeleteMid() {
  if (state.developerTagResetSaving) {
    return;
  }
  const snapshot = state.developerTagResetItem;
  if (!state.developerMode || !state.bilikaraSecret || !snapshot?.fields?.mid) {
    closeDeveloperTagResetModal();
    return;
  }
  state.developerTagResetSaving = true;
  if (elements.developerTagResetConfirm) {
    elements.developerTagResetConfirm.disabled = true;
  }
  if (elements.developerTagResetDeleteMid) {
    elements.developerTagResetDeleteMid.disabled = true;
  }
  try {
    await deleteDeveloperD1EntriesByMid(snapshot);
    state.developerTagResetSaving = false;
    closeDeveloperTagResetModal();
  } catch (error) {
    setAppMessage(error?.message || t("developer.midFailed"), true);
  } finally {
    state.developerTagResetSaving = false;
    if (elements.developerTagResetConfirm) {
      elements.developerTagResetConfirm.disabled = false;
    }
    if (elements.developerTagResetDeleteMid) {
      elements.developerTagResetDeleteMid.disabled = false;
    }
  }
}

function developerFieldValue(value) {
  if (value === null || value === undefined) {
    return "";
  }
  if (typeof value === "object") {
    try {
      return JSON.stringify(value);
    } catch {
      return String(value);
    }
  }
  return String(value).trim();
}

function developerDeleteSnapshot(item) {
  const snapshot = {
    bvid: searchResultBvid(item),
    title: String(item?.title || "").trim(),
    fields: {},
  };
  if (snapshot.bvid) {
    snapshot.fields.bvid = snapshot.bvid;
  }
  const itemKeys = Object.keys(item || {});
  const orderedKeys = [
    ...developerDeletePreferredFieldKeys,
    ...itemKeys.filter((key) => !developerDeletePreferredFieldKeys.includes(key)).sort(),
  ];
  orderedKeys.forEach((key) => {
    if (key === "bvid" && snapshot.fields.bvid) {
      return;
    }
    if (key in (item || {})) {
      snapshot.fields[key] = developerFieldValue(item[key]);
    }
  });
  return snapshot;
}

function createDeveloperTagResetButton(item) {
  const snapshot = developerTagResetSnapshot(item);
  if (!snapshot.bvid) {
    return null;
  }
  const button = document.createElement("button");
  button.type = "button";
  button.className = "toolbar-button developer-reset-tag-button";
  button.dataset.devAction = "reset-tags";
  button.dataset.item = JSON.stringify(snapshot);
  button.textContent = t("common.reset");
  button.title = t("developer.reset");
  return button;
}

function createDeveloperDeleteButton(item) {
  const snapshot = developerDeleteSnapshot(item);
  if (!snapshot.bvid) {
    return null;
  }
  const button = document.createElement("button");
  button.type = "button";
  button.className = "toolbar-button developer-delete-entry-button";
  button.dataset.devAction = "delete-entry";
  button.dataset.item = JSON.stringify(snapshot);
  button.textContent = t("common.delete");
  button.title = t("developer.delete");
  return button;
}

function searchResultCoverUrl(item) {
  const coverUrl = firstSearchResultValue(item, ["cover_url", "cover", "pic", "pic_url", "thumbnail"]);
  return window.BilikaraSongDetail?.normalizeBilibiliImageUrl?.(coverUrl) || coverUrl;
}

function formatCompactCount(value) {
  const raw = String(value ?? "").trim();
  if (!raw) {
    return "";
  }
  const numeric = Number(raw.replace(/,/g, ""));
  if (!Number.isFinite(numeric)) {
    return raw;
  }
  if (numeric >= 100000000) {
    return `${Number((numeric / 100000000).toFixed(numeric >= 1000000000 ? 0 : 1))}亿`;
  }
  if (numeric >= 10000) {
    return `${Number((numeric / 10000).toFixed(numeric >= 100000 ? 0 : 1))}万`;
  }
  return String(Math.round(numeric));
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

function requestResultItemKey(item) {
  return String(
    item?.bvid
      || item?.url
      || item?.id
      || `${item?.title || ""}\n${searchResultOwnerName(item)}`,
  ).trim();
}

function requestDetailOriginForContainer(container, source = "") {
  if (!container) {
    return null;
  }
  if (container === elements.sharedSearchResults || container.closest?.("#request-search-shared")) {
    return { key: "shared", subview: "search", mode: "shared", source: source || "shared" };
  }
  if (container === elements.searchResults || container.closest?.("#request-search-local")) {
    return { key: "local", subview: "search", mode: "local", source: source || "search" };
  }
  if (container === elements.followSongResults || container.closest?.("#request-sources-uids")) {
    return { key: "followed", subview: "sources", mode: "uids", source: source || "modalFollow" };
  }
  if (container === elements.favlistSongResults || container.closest?.("#request-sources-favorites")) {
    return { key: "favorites", subview: "sources", mode: "favorites", source: source || "modalFavlist" };
  }
  if (container === elements.discoverCategoriesPanel || container.closest?.("#request-discover-categories")) {
    return { key: "categories", subview: "discover", mode: "categories", source: source || "discover" };
  }
  if (container === elements.discoverNamePanel || container.closest?.("#request-discover-name")) {
    return { key: "name", subview: "discover", mode: "name", source: source || "discover" };
  }
  if (container === elements.discoverArtistPanel || container.closest?.("#request-discover-artist")) {
    return { key: "artist", subview: "discover", mode: "artist", source: source || "discover" };
  }
  if (container === elements.requestDiscoverPanel || container.closest?.("#request-discover-panel")) {
    const mode = normalizeDiscoverMode(state.discoverMode);
    return { key: mode, subview: "discover", mode, source: source || "discover" };
  }
  return null;
}

function applyRequestResultSelection(row, item, origin) {
  if (!row || !origin?.key) {
    return;
  }
  const itemKey = requestResultItemKey(item);
  row.dataset.requestResultOrigin = origin.key;
  row.dataset.requestResultKey = itemKey;
  const selected = state.requestDetailSelections?.[origin.key];
  const isSelected = Boolean(itemKey && selected?.selectedKey === itemKey);
  row.classList.toggle("is-selected", isSelected);
  row.setAttribute("aria-current", isSelected ? "true" : "false");
}

function requestResultContainerForOrigin(originKey) {
  const containers = {
    shared: elements.sharedSearchResults,
    local: elements.searchResults,
    categories: elements.discoverCategoriesPanel?.querySelector?.("[data-category-browse-results]"),
    name: elements.discoverNamePanel?.querySelector?.("[data-d1-browse-results]"),
    artist: elements.discoverArtistPanel?.querySelector?.("[data-d1-browse-results]"),
    followed: elements.followSongResults,
    favorites: elements.favlistSongResults,
  };
  return containers[originKey] || null;
}

function requestModeControlForOrigin(originKey) {
  if (["shared", "local"].includes(originKey)) {
    return Array.from(elements.searchModeButtons || [])
      .find((button) => button.dataset.searchMode === originKey) || null;
  }
  if (["categories", "name", "artist"].includes(originKey)) {
    return Array.from(elements.discoverModeButtons || [])
      .find((button) => button.dataset.discoverMode === originKey) || null;
  }
  if (originKey === "followed") {
    return Array.from(elements.sourcesModeButtons || [])
      .find((button) => button.dataset.sourcesMode === "uids") || null;
  }
  return Array.from(elements.sourcesModeButtons || [])
    .find((button) => button.dataset.sourcesMode === originKey) || null;
}

function resolveRequestDetailReturnFocus(_previouslyFocused, item) {
  const originKey = String(item?.detailOrigin?.key || "");
  const selectedKey = String(item?.detailSelectedKey || "");
  const container = requestResultContainerForOrigin(originKey);
  const recoveredRow = Array.from(container?.querySelectorAll?.(".search-result-item") || [])
    .find((row) => row.dataset.requestResultKey === selectedKey);
  if (recoveredRow?.isConnected) {
    return recoveredRow;
  }
  if (container?.isConnected && !container.closest?.("[inert]")) {
    if (container.tabIndex < 0) {
      container.tabIndex = -1;
    }
    return container;
  }
  return requestModeControlForOrigin(originKey);
}

function createSearchResultItem(item, options = {}) {
  const row = document.createElement("article");
  row.className = "search-result-item";
  searchResultItemByElement.set(row, item);
  const itemUrl = String(item?.url || "").trim();
  const bvid = searchResultBvid(item);
  if (itemUrl) {
    row.dataset.url = itemUrl;
  }
  if (bvid) {
    row.dataset.bvid = bvid;
  }

  const coverUrl = searchResultCoverUrl(item);
  const cover = document.createElement("div");
  cover.className = "search-result-cover";
  if (coverUrl) {
    const image = document.createElement("img");
    image.src = coverUrl;
    image.alt = "";
    image.loading = "lazy";
    image.referrerPolicy = "no-referrer";
    cover.appendChild(image);
  } else {
    const fallback = document.createElement("span");
    fallback.className = "search-result-cover-fallback";
    fallback.textContent = t("search.thumbnailFallback");
    cover.appendChild(fallback);
    cover.classList.add("is-empty");
  }

  const stats = document.createElement("div");
  stats.className = "search-result-cover-stats";
  const playCount = formatCompactCount(firstSearchResultValue(item, ["played_count", "play_count", "play", "view", "views"]));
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
  if (options.showDeveloperActions !== false) {
    let tools = cover;
    if (options.review && state.developerMode && state.bilikaraSecret && bvid) {
      tools = document.createElement("div");
      tools.className = "review-cover-actions";
      cover.appendChild(tools);
      const approve = document.createElement("button");
      approve.type = "button";
      approve.className = "toolbar-button developer-approve-entry-button";
      approve.dataset.devAction = "approve-entry";
      approve.dataset.bvid = bvid;
      approve.title = t("search.reviewApproveOneTitle");
      const pending = state.pendingReviewApproval?.bvid === bvid;
      approve.textContent = t(pending ? "search.reviewApproving" : "search.reviewApproveOne");
      if (pending) approve.setAttribute("aria-busy", "true");
      approve.disabled = Boolean(state.pendingReviewApproval || state.pendingReviewLoading || state.pendingReviewApproving || state.developerTagResetSaving);
      tools.appendChild(approve);
    }
    const developerDeleteButton = createDeveloperDeleteButton(item);
    if (developerDeleteButton) {
      tools.appendChild(developerDeleteButton);
      cover.classList.add("has-developer-actions");
    }
    const developerResetButton = createDeveloperTagResetButton(item);
    if (developerResetButton) {
      tools.appendChild(developerResetButton);
      cover.classList.add("has-developer-actions");
    }
  }

  const body = document.createElement("div");
  body.className = "search-result-meta search-result-body";

  const title = document.createElement("div");
  title.className = "search-result-title";
  title.textContent = String(item.title || "");

  const url = createSearchResultUrlLine(item);

  const button = document.createElement("button");
  button.type = "button";
  button.className = "next-button search-result-add";
  button.dataset.url = itemUrl;
  button.textContent = t("search.add");

  body.append(title, url);
  row.append(cover, body);
  if (options.showPrimaryAction !== false) {
    row.appendChild(button);
  }
  applyRequestResultSelection(row, item, options.requestOrigin);
  return row;
}

// Mobile browse results reuse Remote's page model, gestures, footer and cache.
// Keep the Android-named compatibility hooks; desktop retains its own workflow.
const androidBrowsePages = new WeakMap();
function androidBrowseEnabled() {
  return ["android", "ios"].includes(document.documentElement.dataset.hostPlatform) && Boolean(window.BilikaraResultPager);
}
function androidBrowseFrame(container, renderPage) {
  let record = androidBrowsePages.get(container);
  if (!record) {
    const frame = document.createElement("div");
    frame.className = "android-result-frame";
    container.before(frame); frame.append(container);
    record = {frame, renderPage};
    const toolFooter = container.closest(".catalog-tool-frame")?.querySelector(".catalog-tool-footer");
    record.pager = window.BilikaraResultPager.create(container, {
      footer: toolFooter || frame, fit:true, minimumFrame: toolFooter ? frame : null,
      minimumRows:() => document.documentElement.dataset.hostLayout === "portrait" && container.classList.contains("search-results") ? 3 : 1,
      translate: t, reportError: message => setAppMessage(message, true),
      retainPages:true,
      onCommit:(items, target) => {
        const origin = requestDetailOriginForContainer(container);
        target.querySelectorAll(".search-result-item").forEach((row, index) => applyRequestResultSelection(row, items[index], origin));
      },
      renderItems: (items, message, target = container) => record.renderPage(items, message, target),
    });
    androidBrowsePages.set(container, record);
  }
  record.renderPage = renderPage;
  record.frame.hidden = container.classList.contains("hidden");
  return record;
}
function hideAndroidBrowsePages(container) {
  const record = androidBrowsePages.get(container);
  if (record) { record.frame.hidden = true; record.pager.hide(); }
}
function androidBrowseOptions(container, items, emptyText) {
  const owner = requestDetailOriginForContainer(container)?.key;
  let data = {}, key = owner, loading = false, load = null, positionKey;
  if (container.hasAttribute("data-pending-review-results")) {
    key = positionKey = `review-${state.pendingReviewSeq}-${state.pendingReviewPage || 0}`;
  } else if (owner === "shared" || owner === "local") {
    const mode = state.searchModeState[owner];
    data = mode.pageData || {}; loading = mode.loading;
    key = JSON.stringify([owner, mode.submitted, mode.seq, owner === "shared" ? state.sharedSearchSeq : 0]);
    const query = mode.submitted;
    if (typeof data.has_more === "boolean") load = page => (owner === "shared" ? searchCatalog : searchGatchaCache)(query, page);
  } else if (owner === "name" || owner === "artist") {
    const mode = d1BrowseModeState(owner);
    data = mode.itemData || {}; loading = state.d1BrowseLoading;
    const query = {kind:owner, letter:mode.letter, tag:mode.tag, locale:mode.locale, query:mode.query};
    key = JSON.stringify([query, mode.seq]);
    if (typeof data.has_more === "boolean") load = page => fetchD1Browse({...query, ...page});
  } else if (owner === "categories") {
    const category = selectedCategoryBrowseDefinition();
    data = {matched_count:state.categoryBrowseMatchedCount, has_more:state.categoryBrowseHasMore};
    loading = state.categoryBrowseLoading;
    const query = {tags:category?.tags || [], query:state.categoryBrowseQuery};
    key = JSON.stringify([query, state.categoryBrowseSeq]);
    load = page => fetchD1CategoryBrowse({...query, ...page});
  } else if (owner === "followed" || owner === "favorites") {
    const favorites = owner === "favorites";
    data = (favorites ? state.favlistBrowseData : state.followBrowseData) || {};
    const selected = favorites ? state.favlistBrowseSelectedFolderId : state.followBrowseSelectedUid;
    const query = String(data.query || ""); loading = favorites ? state.favlistBrowseLoading : state.followBrowseLoading;
    key = JSON.stringify([owner, selected, query, favorites ? state.favlistBrowseSeq : state.followBrowseSeq]);
    positionKey = JSON.stringify([owner, selected, query]);
    if (typeof data.has_more === "boolean") load = page => (favorites ? fetchGatchaFavlistBrowse : fetchGatchaBrowse)(selected, query, page);
  }
  const limited = !load;
  const total = !limited && Number.isSafeInteger(data.matched_count) && data.matched_count >= 0
    ? data.matched_count : limited || data.has_more === false ? items.length : null;
  return {key, positionKey, items, emptyText, total, hasMore:Boolean(data.has_more), limited, load, loading, language:state.language,
    readSize:["shared","local"].includes(owner) ? 72 : undefined,
    readAhead:load ? 2 : 0, prefetch:Boolean(load)};
}
function androidGridPages(container, items, key, renderPage, {loading = false, emptyText = ""} = {}) {
  const record = androidBrowseFrame(container, renderPage);
  const signature = JSON.stringify([key, items]);
  if (record.signature !== signature) { record.signature = signature; record.items = items; }
  record.pager.update({key, items:record.items, total:items.length,
    limited:true, loading, emptyText, language:state.language});
}

function renderSearchResultItems(container, items, emptyText = t("search.empty")) {
  if (container && androidBrowseEnabled() && requestDetailOriginForContainer(container)) {
    container.classList.remove("hidden");
    const record = androidBrowseFrame(container, (page, message, target) => renderSearchResultPage(target, page, message, container));
    record.pager.update(androidBrowseOptions(container, items, emptyText));
    return;
  }
  renderSearchResultPage(container, items, emptyText);
}
function renderSearchResultPage(container, items, emptyText, originContainer = container) {
  if (!container) {
    return;
  }
  container.classList.remove("hidden");

  if (!items.length) {
    const empty = document.createElement("div");
    empty.className = "search-empty";
    empty.textContent = emptyText;
    container.replaceChildren(empty);
    return;
  }

  const requestOrigin = requestDetailOriginForContainer(originContainer);
  const review = originContainer.hasAttribute("data-pending-review-results");
  container.replaceChildren(...items.map(item => createSearchResultItem(item, {requestOrigin, review})));
}

const renderedDiscoverResults = new WeakMap();
function renderDiscoverResultItems(container, items, emptyText) {
  if (androidBrowseEnabled() || !items.length) {
    renderedDiscoverResults.delete(container);
    renderSearchResultItems(container, items, emptyText);
    return;
  }
  const previous = renderedDiscoverResults.get(container);
  if (previous && previous.language === state.language && previous.items.length === container.childElementCount) {
    if (previous.items === items) return;
    if (items.length >= previous.items.length && previous.items.every((item, index) => items[index] === item)) {
      appendSearchResultItems(container, items.slice(previous.items.length));
      previous.items = items;
      return;
    }
  }
  renderSearchResultItems(container, items, emptyText);
  renderedDiscoverResults.set(container, {items, language:state.language});
}

function appendSearchResultItems(container, items) {
  if (!container || !items.length) {
    return;
  }
  const existingEmpty = container.querySelector(".search-empty");
  if (existingEmpty) {
    existingEmpty.remove();
  }
  container.classList.remove("hidden");

  const requestOrigin = requestDetailOriginForContainer(container);
  items.forEach((item) => {
    const row = createSearchResultItem(item, { requestOrigin });
    container.appendChild(row);
  });
}

function renderSearchResults(items) {
  renderSearchResultItems(elements.searchResults, items);
}

function d1BrowseTitle(kind = state.d1BrowseKind) {
  return kind === "artist" ? t("search.artistBrowse") : t("search.nameBrowse");
}

function d1BrowsePickLetterText(kind = state.d1BrowseKind) {
  return kind === "artist" ? t("search.browsePickArtistLetter") : t("search.browsePickLetter");
}

function d1BrowseSearchPlaceholder(kind = state.d1BrowseKind) {
  return state.d1BrowseLevel === "items"
    ? t("search.browseItemPlaceholder")
    : t("search.tagBrowsePlaceholder", { title: d1BrowseTitle(kind) });
}

const D1_BROWSE_ITEM_LIMIT = 450;
const D1_BROWSE_TAG_LIMIT = 450;
const D1_BROWSE_LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZ#".split("");
const CATEGORY_BROWSE_PAGE_SIZE = 100;
const CATEGORY_BROWSE_IMAGE_URLS = [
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

function categoryBrowseUsesFullFieldSearch(tag) {
  return window.BilikaraCatalogCategories?.usesFullField(tag) || false;
}

function d1BrowseItemKey(item) {
  return String(item?.bvid || item?.url || item?.id || `${item?.title || ""}\n${searchResultOwnerName(item)}`).trim();
}

function d1BrowseModeState(kind = state.d1BrowseKind || state.discoverMode) {
  const normalized = kind === "artist" ? "artist" : "name";
  if (!state.d1BrowseModes[normalized]) state.d1BrowseModes[normalized] = {
    level: "alphabet", letter: "", tag: "", locale: "", query: "", data: null,
    tagData: null, itemData: null, loading: false, seq: 0, error: "",
    scrollPositions: { alphabet: 0, tags: 0, items: 0 },
  };
  const mode = state.d1BrowseModes[normalized];
  mode.level = normalizedD1BrowseLevel(mode.level);
  if (!mode.scrollPositions) mode.scrollPositions = { alphabet: 0, tags: 0, items: 0 };
  if (mode.tagData == null) mode.tagData = mode.level === "tags" ? mode.data : null;
  if (mode.itemData == null) mode.itemData = mode.level === "items" ? mode.data : null;
  return mode;
}

function rememberD1BrowseMode(kind = state.d1BrowseKind) {
  if (!kind) {
    return;
  }
  const mode = d1BrowseModeState(kind);
  mode.level = normalizedD1BrowseLevel(state.d1BrowseLevel);
  mode.letter = state.d1BrowseLetter;
  mode.tag = state.d1BrowseTag;
  mode.locale = state.d1BrowseLocale;
  mode.query = state.d1BrowseQuery;
  mode.data = state.d1BrowseData;
  mode.loading = state.d1BrowseLoading;
  mode.seq = state.d1BrowseSeq;
  mode.error = state.d1BrowseError;
}

function restoreD1BrowseMode(kind) {
  const normalized = kind === "artist" ? "artist" : "name";
  const mode = d1BrowseModeState(normalized);
  state.d1BrowseKind = normalized;
  state.d1BrowseLevel = normalizedD1BrowseLevel(mode.level);
  state.d1BrowseLetter = mode.letter;
  state.d1BrowseTag = mode.tag;
  state.d1BrowseLocale = mode.locale;
  state.d1BrowseQuery = mode.query;
  state.d1BrowseData = mode.data;
  state.d1BrowseLoading = mode.loading;
  state.d1BrowseSeq = mode.seq;
  state.d1BrowseError = mode.error;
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
        coverUrl: CATEGORY_BROWSE_IMAGE_URLS[imageIndex] || "",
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

function mergeCategoryBrowseItems(existingItems, nextItems) {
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

function ensureD1BrowseView() {
  const container = state.d1BrowseKind === "artist"
    ? elements.discoverArtistPanel
    : elements.discoverNamePanel;
  if (!container) {
    return null;
  }
  let view = container.querySelector("[data-d1-browse-view]");
  if (view) {
    return view;
  }
  container.textContent = "";
  view = document.createElement("div");
  view.className = "tag-browser";
  view.dataset.d1BrowseView = "1";
  view.innerHTML = `
    <form class="tag-browser-search" data-d1-browse-search>
      <input type="text" autocomplete="off" data-d1-browse-query>
      <button type="submit" class="next-button" data-d1-browse-submit></button>
    </form>
    <div class="tag-browser-alphabet" data-d1-browse-alphabet></div>
    <div class="tag-browser-nav">
      <button type="button" class="tag-browser-back hidden" data-d1-browse-back></button>
      <div class="tag-browser-current" data-d1-browse-current></div>
    </div>
    <div class="tag-browser-tags" data-d1-browse-tags></div>
    <div class="search-results hidden" data-d1-browse-results></div>
    <p class="gatcha-message tag-browser-message" data-d1-browse-message role="status"></p>
  `;
  container.appendChild(view);
  return view;
}

function renderD1BrowseView() {
  const view = ensureD1BrowseView();
  if (!view) {
    return;
  }
  const kind = state.d1BrowseKind || "name";
  const mode = d1BrowseModeState(kind);
  const level = normalizedD1BrowseLevel(mode.level);
  state.d1BrowseLevel = level;
  const queryInput = view.querySelector("[data-d1-browse-query]");
  const alphabet = view.querySelector("[data-d1-browse-alphabet]");
  const backButton = view.querySelector("[data-d1-browse-back]");
  const current = view.querySelector("[data-d1-browse-current]");
  const navigation = current?.closest(".tag-browser-nav");
  const tagGrid = view.querySelector("[data-d1-browse-tags]");
  observeHostScrollInsets(tagGrid);
  const results = view.querySelector("[data-d1-browse-results]");
  const message = view.querySelector("[data-d1-browse-message]");

  if (queryInput && document.activeElement !== queryInput) {
    queryInput.value = state.d1BrowseQuery || "";
  }
  if (queryInput) {
    queryInput.placeholder = d1BrowseSearchPlaceholder(kind);
  }
  if (alphabet) {
    const collapsed = ["android", "ios"].includes(globalThis.document?.documentElement?.dataset?.hostPlatform) && level !== "alphabet";
    alphabet.classList.toggle("hidden", collapsed);
    view.classList.toggle("is-browsing-tags", collapsed);
    alphabet.innerHTML = "";
    D1_BROWSE_LETTERS.forEach((letter) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "tag-letter-button";
      button.dataset.letter = letter;
      button.textContent = letter;
      button.classList.toggle("active", state.d1BrowseLetter === letter);
      button.disabled = state.d1BrowseLoading;
      alphabet.appendChild(button);
    });
  }
  if (backButton) {
    backButton.textContent = t("common.back");
    backButton.classList.toggle("hidden", level === "alphabet");
    backButton.disabled = false;
  }
  navigation?.classList.toggle("hidden", level === "alphabet");

  const tags = Array.isArray(mode.tagData?.tags) ? mode.tagData.tags : [];
  const items = Array.isArray(mode.itemData?.items) ? mode.itemData.items : [];
  if (current) {
    const parts = [];
    if (level !== "alphabet" && state.d1BrowseLetter) {
      parts.push(state.d1BrowseLetter);
    }
    if (level === "items" && state.d1BrowseTag) {
      parts.push(state.d1BrowseTag);
    }
    current.textContent = parts.join(" / ");
  }
  if (tagGrid) {
    if (!androidBrowseEnabled()) tagGrid.innerHTML = "";
    tagGrid.classList.toggle("hidden", level === "items");
    if (level === "items") hideAndroidBrowsePages(tagGrid);
    if (androidBrowseEnabled() && level !== "items") {
      const emptyText = state.d1BrowseLoading ? t("search.browseLoading")
        : level === "alphabet" ? d1BrowsePickLetterText(kind) : t("search.browseNoTags");
      androidGridPages(tagGrid, level === "alphabet" || state.d1BrowseLoading ? [] : tags,
        JSON.stringify([kind, mode.letter, mode.query, mode.seq]), (entries, message, target) => {
          target.replaceChildren();
          if (!entries.length) {
            const empty = document.createElement("div"); empty.className = "search-empty"; empty.textContent = message; target.append(empty);
          }
          for (const entry of entries) {
            const button = document.createElement("button"); button.type = "button"; button.className = "tag-browser-tag";
            button.dataset.tag = String(entry.tag || ""); button.dataset.locale = String(entry.locale || "");
            const name = document.createElement("span"); name.className = "tag-browser-tag-name"; name.textContent = String(entry.tag || "");
            const count = document.createElement("span"); count.className = "tag-browser-tag-count";
            count.textContent = t("search.browseTagCount", {count:Number(entry.count || 0)}); button.append(name, count); target.append(button);
          }
        }, {loading:state.d1BrowseLoading, emptyText});
    } else if (level !== "items") {
      if (state.d1BrowseLoading) {
        const loading = document.createElement("div");
        loading.className = "search-empty";
        loading.textContent = t("search.browseLoading");
        tagGrid.appendChild(loading);
      } else if (level === "alphabet") {
        const empty = document.createElement("div");
        empty.className = "search-empty";
        empty.textContent = d1BrowsePickLetterText(kind);
        tagGrid.appendChild(empty);
      } else if (!tags.length) {
        const empty = document.createElement("div");
        empty.className = "search-empty";
        empty.textContent = t("search.browseNoTags");
        tagGrid.appendChild(empty);
      } else {
        tags.forEach((entry) => {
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
          count.textContent = t("search.browseTagCount", { count: Number(entry.count || 0) });
          button.append(name, count);
          tagGrid.appendChild(button);
        });
      }
    }
  }
  if (results) {
    if (level === "items") {
      renderDiscoverResultItems(results, items, state.d1BrowseLoading ? t("search.browseLoading") : t("search.sharedNoResults"));
    } else {
      hideAndroidBrowsePages(results);
      results.innerHTML = "";
      results.classList.add("hidden");
    }
  }
  if (message) message.textContent = "";
  window.BilikaraBrowseSearch?.sync(view.querySelector("[data-d1-browse-search]"), navigation, {
    key: JSON.stringify([kind, mode.letter, mode.tag, mode.locale]),
    title: mode.tag || [d1BrowseTitle(kind), mode.letter].filter(Boolean).join(" / "),
    query: mode.query, loading: mode.loading, translate: t, available: level !== "alphabet",
  });
}

async function loadD1Browse({ kind = state.d1BrowseKind || "name", letter = state.d1BrowseLetter, query = state.d1BrowseQuery, tag = "", locale = "" } = {}) {
  const normalizedKind = kind === "artist" ? "artist" : "name";
  const normalizedLetter = String(letter || "").trim().toUpperCase();
  const normalizedQuery = String(query || "").trim();
  const normalizedTag = String(tag || "").trim();
  const normalizedLocale = String(locale || "").trim();
  const targetLevel = normalizedTag ? "items" : "tags";
  const isolatedMode = typeof d1BrowseModeState === "function"
    ? d1BrowseModeState(normalizedKind)
    : null;
  const searchSeq = (isolatedMode?.seq ?? state.d1BrowseSeq) + 1;
  if (isolatedMode) {
    isolatedMode.level = targetLevel;
    isolatedMode.letter = normalizedLetter;
    isolatedMode.query = normalizedQuery;
    isolatedMode.tag = normalizedTag;
    isolatedMode.locale = normalizedLocale;
    isolatedMode.loading = true;
    isolatedMode.error = "";
    isolatedMode.seq = searchSeq;
    isolatedMode.scrollPositions[targetLevel] = 0;
  }
  state.d1BrowseKind = normalizedKind;
  state.d1BrowseLevel = targetLevel;
  state.d1BrowseLetter = normalizedLetter;
  state.d1BrowseQuery = normalizedQuery;
  state.d1BrowseTag = normalizedTag;
  state.d1BrowseLocale = normalizedLocale;
  state.d1BrowseLoading = true;
  state.d1BrowseError = "";
  state.d1BrowseSeq = searchSeq;
  renderD1BrowseView();
  if (state.discoverMode === normalizedKind && typeof restoreRequestScrollPosition === "function") {
    restoreRequestScrollPosition();
  }
  try {
    const data = await fetchD1Browse({
      kind: normalizedKind,
      letter: normalizedLetter,
      query: normalizedQuery,
      tag: normalizedTag,
      locale: normalizedLocale,
      limit: normalizedTag ? D1_BROWSE_ITEM_LIMIT : D1_BROWSE_TAG_LIMIT,
    });
    if ((isolatedMode?.seq ?? state.d1BrowseSeq) !== searchSeq) {
      return;
    }
    if (isolatedMode) {
      if (targetLevel === "items") {
        isolatedMode.itemData = data || {};
      } else {
        isolatedMode.tagData = data || {};
      }
      isolatedMode.data = data || {};
    }
    if (!isolatedMode || state.d1BrowseKind === normalizedKind) {
      state.d1BrowseData = data || {};
    }
  } catch (error) {
    if ((isolatedMode?.seq ?? state.d1BrowseSeq) === searchSeq) {
      if (isolatedMode) {
        isolatedMode.error = error.message;
      }
      if (!isolatedMode || state.d1BrowseKind === normalizedKind) {
        state.d1BrowseError = error.message;
      }
      setAppMessage(error.message, true);
    }
  } finally {
    if ((isolatedMode?.seq ?? state.d1BrowseSeq) === searchSeq) {
      if (isolatedMode) {
        isolatedMode.loading = false;
      }
      if (!isolatedMode || state.d1BrowseKind === normalizedKind) {
        state.d1BrowseLoading = false;
        if (isolatedMode) {
          state.d1BrowseLevel = normalizedD1BrowseLevel(isolatedMode.level);
          state.d1BrowseData = targetLevel === "items"
            ? isolatedMode.itemData
            : isolatedMode.tagData;
          state.d1BrowseError = isolatedMode.error;
        }
        renderD1BrowseView();
      }
    }
  }
}

// All advanced tools share the same bounded body/footer ownership. Keep the
// resident Back node (and its handlers) when a tool rebuilds its own content.
function clearCatalogToolContent() {
  const back = elements.catalogAdvancedBack;
  const restoreBackFocus = Boolean(back && document.activeElement === back);
  if (back) elements.catalogAdvancedView.prepend(back);
  elements.catalogAdvancedContent.textContent = "";
  return restoreBackFocus;
}

function mountCatalogToolFrame(view, restoreBackFocus = false) {
  view.classList.add("catalog-tool-frame");
  const body = document.createElement("div");
  body.className = "catalog-tool-scroll";
  const footer = document.createElement("div");
  footer.className = "catalog-tool-footer";
  for (const child of Array.from(view.children)) {
    const destination = child.matches(".pending-review-message, .pending-review-actions") ? footer : body;
    destination.append(child);
  }
  if (elements.catalogAdvancedBack) body.prepend(elements.catalogAdvancedBack);
  view.append(body);
  if (footer.childElementCount) view.append(footer);
  elements.catalogAdvancedContent.appendChild(view);
  if (restoreBackFocus) elements.catalogAdvancedBack.focus({preventScroll: true});
}

function ensurePendingReviewView() {
  if (!elements.catalogAdvancedContent) {
    return null;
  }
  let view = elements.catalogAdvancedContent.querySelector("[data-pending-review-view]");
  if (view) {
    return view;
  }
  const restoreBackFocus = clearCatalogToolContent();
  view = document.createElement("div");
  view.className = "pending-review-browser";
  view.dataset.pendingReviewView = "1";
  view.innerHTML = `
    <div class="pending-review-head">
      <div class="pending-review-title-block">
        <p class="section-tag" data-pending-review-eyebrow data-i18n="search.reviewTag"></p>
        <h2 tabindex="-1" data-pending-review-title data-i18n="search.reviewPending"></h2>
      </div>
      <button type="button" class="toolbar-button" data-pending-review-refresh></button>
    </div>
    <div class="search-results pending-review-results hidden" data-pending-review-results></div>
    <p class="gatcha-message pending-review-message" data-pending-review-message role="status"></p>
    <div class="pending-review-actions blacklist-pagination" data-review-batches hidden>
      <button type="button" class="toolbar-button" data-review-step="-1"></button>
      <span data-review-batch-number></span>
      <button type="button" class="toolbar-button" data-review-step="1"></button>
    </div>
    <div class="pending-review-actions">
      <button type="button" class="toolbar-button danger-button" data-pending-review-reject></button>
      <button type="button" class="next-button" data-pending-review-approve></button>
    </div>
  `;
  view.querySelector("[data-pending-review-refresh]").addEventListener("click", () => loadPendingReviewItems({force:true}));
  view.querySelector("[data-review-batches]").addEventListener("click", event => {
    const button = event.target.closest("[data-review-step]");
    if (button && !button.disabled) void changePendingReviewPage(Number(button.dataset.reviewStep));
  });
  mountCatalogToolFrame(view, restoreBackFocus);
  return view;
}

function renderPendingReviewView(controlsOnly = false) {
  if (state.catalogAdvancedTool !== "review") return;
  const view = controlsOnly
    ? elements.catalogAdvancedContent?.querySelector("[data-pending-review-view]")
    : ensurePendingReviewView();
  if (!view) {
    return;
  }
  const eyebrow = view.querySelector("[data-pending-review-eyebrow]");
  const title = view.querySelector("[data-pending-review-title]");
  const refreshButton = view.querySelector("[data-pending-review-refresh]");
  const results = view.querySelector("[data-pending-review-results]");
  const message = view.querySelector("[data-pending-review-message]");
  const approveButton = view.querySelector("[data-pending-review-approve]");
  const rejectButton = view.querySelector("[data-pending-review-reject]");
  const items = Array.isArray(state.pendingReviewItems) ? state.pendingReviewItems : [];
  const busy = Boolean(state.pendingReviewLoading || state.pendingReviewApproving || state.pendingReviewApproval || state.developerTagResetSaving);

  if (eyebrow) {
    eyebrow.textContent = t("search.reviewTag");
  }
  if (title) {
    title.textContent = t("search.reviewPending");
  }
  const batches = view.querySelector("[data-review-batches]");
  if (batches) {
    const count = state.pendingReviewPages?.length || 0;
    batches.classList.toggle("hidden", count < 2);
    batches.hidden = count < 2;
    const page = state.pendingReviewPage || 0;
    batches.querySelector("[data-review-batch-number]").textContent = t("search.reviewBatch", {page:page + 1, count});
    for (const control of batches.querySelectorAll("[data-review-step]")) {
      const step = Number(control.dataset.reviewStep);
      const target = page + step;
      const loading = state.pendingReviewPageTarget === target;
      control.disabled = busy || target < 0 || target >= count;
      if (loading) control.setAttribute("aria-busy","true");
      else control.removeAttribute("aria-busy");
      control.textContent = t(loading ? "search.reviewLoading" : step < 0 ? "search.reviewPreviousBatch" : "search.reviewNextBatchButton");
    }
  }
  if (refreshButton) {
    const refreshing = state.pendingReviewLoading && state.pendingReviewPageTarget == null;
    refreshButton.textContent = t(refreshing ? "search.reviewLoading" : "search.reviewRefresh");
    refreshButton.disabled = busy;
    if (refreshing) refreshButton.setAttribute("aria-busy", "true");
    else refreshButton.removeAttribute("aria-busy");
  }
  if (message) {
    let text = state.pendingReviewMessage || "";
    if (state.pendingReviewError) {
      text = state.pendingReviewError;
    } else if (state.pendingReviewLoading) {
      text = t("search.reviewLoading");
    } else if (!text && items.length) {
      text = t("search.reviewFound", {
        count: items.length,
        total: state.pendingReviewTotal,
        exportCount: state.pendingReviewExportCount,
      });
    }
    message.textContent = text;
    message.classList.toggle("is-error", Boolean(state.pendingReviewError));
  }
  if (approveButton) {
    approveButton.textContent = state.pendingReviewApproving ? t("search.reviewApproving") : t("search.reviewApprove");
    approveButton.disabled = busy || !items.length;
    if (state.pendingReviewApproving) approveButton.setAttribute("aria-busy", "true");
    else approveButton.removeAttribute("aria-busy");
  }
  if (rejectButton) {
    rejectButton.textContent = t("search.reviewRejectPage");
    rejectButton.disabled = busy || !items.length || !state.developerMode;
  }
  if (results && !controlsOnly) {
    const morePending = state.pendingReviewPages?.length > 1 && state.pendingReviewTotal > 0;
    const emptyText = morePending ? t("search.reviewNextBatch") : t("search.reviewEmpty");
    renderSearchResultItems(results, items, state.pendingReviewLoading ? t("search.reviewLoading") : emptyText);
  }
  if (controlsOnly) {
    for (const control of results?.querySelectorAll(".review-cover-actions button") || []) {
      control.disabled = busy;
      if (control.dataset.devAction === "approve-entry") {
        const pending = state.pendingReviewApproval?.bvid === control.dataset.bvid;
        if (pending) control.setAttribute("aria-busy", "true");
        else control.removeAttribute("aria-busy");
        control.textContent = t(pending ? "search.reviewApproving" : "search.reviewApproveOne");
      }
    }
  }
}

async function approvePendingReviewEntry(button, keyboardActivated = false) {
  const bvid = button.dataset.bvid;
  if (button.disabled || !state.developerMode || !state.bilikaraSecret || state.pendingReviewApproval ||
      state.pendingReviewLoading || state.pendingReviewApproving || state.developerTagResetSaving ||
      !state.pendingReviewItems.some(item => searchResultBvid(item) === bvid)) return;
  const view = keyboardActivated && button.closest("[data-pending-review-view]");
  const selector = '[data-pending-review-results] button[data-dev-action="approve-entry"]';
  const index = view ? Array.from(view.querySelectorAll(selector)).indexOf(button) : -1;
  const approval = {bvid};
  state.pendingReviewApproval = approval;
  state.pendingReviewMessage = "";
  state.pendingReviewError = "";
  renderPendingReviewView(true);
  try {
    const result = await approvePendingReviewItems([bvid]);
    if (state.pendingReviewApproval !== approval) return;
    // An empty confirmed set means the Worker already removed this record.
    if (!Array.isArray(result?.approved_bvids)) throw new Error(t("error.requestFailed"));
    if (!result.approved_bvids.length || result.updated === 0) state.pendingReviewMessage = t("search.reviewAlreadyHandled", {bvid});
    removePendingReviewItem(bvid, {keepPosition:true});
  } catch (error) {
    if (state.pendingReviewApproval === approval) state.pendingReviewError = error?.message || t("error.requestFailed");
  } finally {
    button.disabled = false;
    button.removeAttribute("aria-busy");
    button.textContent = t("search.reviewApproveOne");
    if (state.pendingReviewApproval === approval) {
      state.pendingReviewApproval = null;
      renderPendingReviewView(true);
      if (index >= 0 && view.isConnected && (document.activeElement === document.body || document.activeElement === button)) {
        const buttons = view.querySelectorAll(selector);
        const target = buttons[Math.min(index, buttons.length - 1)] || view.querySelector("[data-pending-review-title]");
        target?.focus({preventScroll:true});
      }
    }
  }
}

async function loadPendingReviewItems({ force = false } = {}) {
  if (!state.developerMode || !state.bilikaraSecret) {
    state.pendingReviewItems = [];
    state.pendingReviewLoaded = false;
    state.pendingReviewMessage = "";
    state.pendingReviewError = t("search.reviewNeedDeveloper");
    renderPendingReviewView();
    return;
  }
  if (state.pendingReviewApproval || state.pendingReviewApproving || state.developerTagResetSaving || state.pendingReviewLoading ||
      (!force && state.pendingReviewAttempted)) {
    renderPendingReviewView();
    return;
  }
  state.pendingReviewAttempted = true;
  const reviewSeq = state.pendingReviewSeq + 1;
  state.pendingReviewSeq = reviewSeq;
  state.pendingReviewLoading = true;
  state.pendingReviewMessage = "";
  state.pendingReviewError = "";
  renderPendingReviewView();
  try {
    const payload = await fetchPendingReviewItems();
    if (state.pendingReviewSeq !== reviewSeq) {
      return;
    }
    if (!Array.isArray(payload?.items) || !Array.isArray(payload.remaining_keys)) throw new Error(t("error.requestFailed"));
    state.pendingReviewItems = payload.items;
    state.pendingReviewPage = 0;
    state.pendingReviewPages = [{items:payload.items}];
    for (let offset = 0; offset < payload.remaining_keys.length; offset += 20) {
      state.pendingReviewPages.push({keys:payload.remaining_keys.slice(offset, offset + 20)});
    }
    state.pendingReviewTotal = Number(payload?.total_pending || 0);
    state.pendingReviewExportCount = Number(payload?.export_count || 0);
    state.pendingReviewLoaded = true;
  } catch (error) {
    if (state.pendingReviewSeq === reviewSeq) {
      state.pendingReviewError = error?.message || t("error.requestFailed");
    }
  } finally {
    if (state.pendingReviewSeq === reviewSeq) {
      state.pendingReviewLoading = false;
      renderPendingReviewView();
    }
  }
}

async function changePendingReviewPage(step) {
  const pages = state.pendingReviewPages;
  const target = state.pendingReviewPage + step;
  const page = pages?.[target];
  if (!page || !state.pendingReviewLoaded || !state.developerMode || !state.bilikaraSecret || state.pendingReviewLoading ||
      state.pendingReviewApproval || state.pendingReviewApproving || state.developerTagResetSaving) return;
  pages[state.pendingReviewPage].items = state.pendingReviewItems;
  state.pendingReviewPageTarget = target;
  state.pendingReviewLoading = true;
  state.pendingReviewMessage = "";
  state.pendingReviewError = "";
  renderPendingReviewView(true);
  try {
    if (!page.items) {
      const result = await fetchPendingReviewItems(page.keys);
      if (pages !== state.pendingReviewPages) return;
      if (!Array.isArray(result?.items)) throw new Error(t("error.requestFailed"));
      page.items = result.items;
      const skipped = page.keys.length - page.items.length;
      state.pendingReviewTotal -= skipped;
      if (skipped) state.pendingReviewMessage = t("search.reviewSkipped", {skipped});
    }
    state.pendingReviewPage = target;
    state.pendingReviewItems = page.items;
  } catch (error) {
    if (pages === state.pendingReviewPages) state.pendingReviewError = error?.message || t("error.requestFailed");
  } finally {
    if (pages === state.pendingReviewPages) {
      state.pendingReviewLoading = false;
      state.pendingReviewPageTarget = null;
      renderPendingReviewView();
    }
  }
}

function removePendingReviewItem(bvid, {keepPosition = false} = {}) {
  const normalizedBvid = String(bvid || "").trim();
  if (!normalizedBvid || !Array.isArray(state.pendingReviewItems)) {
    return false;
  }
  const nextItems = state.pendingReviewItems.filter((item) => searchResultBvid(item) !== normalizedBvid);
  if (nextItems.length === state.pendingReviewItems.length) {
    return false;
  }
  state.pendingReviewItems = nextItems;
  state.pendingReviewTotal = Math.max(0, Number(state.pendingReviewTotal || 0) - 1);
  const exhausted = nextItems.length === 0;

  const view = elements.catalogAdvancedContent?.querySelector("[data-pending-review-view]");
  if (view) {
    const scroll = keepPosition && (view.querySelector(".result-page-viewport") || view.querySelector(".catalog-tool-scroll"));
    const top = scroll?.scrollTop;
    const results = view.querySelector("[data-pending-review-results]");
    const row = keepPosition && !exhausted && !androidBrowseEnabled()
      && Array.from(results.children).find(node => node.dataset.bvid === normalizedBvid);
    if (row) {
      row.remove();
      renderPendingReviewView(true);
    } else {
      renderPendingReviewView();
    }
    if (scroll) scroll.scrollTop = top;
  }
  return exhausted;
}

async function approvePendingReviewVisibleItems() {
  if (!state.developerMode || !state.bilikaraSecret || state.pendingReviewLoading
    || state.pendingReviewApproving || state.pendingReviewApproval || state.developerTagResetSaving) {
    return;
  }
  const bvids = (Array.isArray(state.pendingReviewItems) ? state.pendingReviewItems : [])
    .map((item) => searchResultBvid(item))
    .filter(Boolean);
  if (!bvids.length) {
    return;
  }
  const reviewSeq = state.pendingReviewSeq;
  state.pendingReviewApproving = true;
  state.pendingReviewMessage = "";
  state.pendingReviewError = "";
  renderPendingReviewView();
  try {
    const payload = await approvePendingReviewItems(bvids);
    if (reviewSeq !== state.pendingReviewSeq) return;
    if (!Array.isArray(payload?.approved_bvids)) throw new Error(t("error.requestFailed"));
    const count = payload.updated ?? payload.approved_bvids.length;
    state.pendingReviewMessage = t("search.reviewApproved", {count, skipped:bvids.length - count});
    const handled = new Set(bvids);
    const remaining = state.pendingReviewItems.filter(item => !handled.has(searchResultBvid(item)));
    state.pendingReviewTotal -= state.pendingReviewItems.length - remaining.length;
    state.pendingReviewItems = remaining;
  } catch (error) {
    if (reviewSeq === state.pendingReviewSeq) state.pendingReviewError = error?.message || t("error.requestFailed");
  } finally {
    if (reviewSeq === state.pendingReviewSeq) {
      state.pendingReviewApproving = false;
      renderPendingReviewView();
    }
  }
}

function createBlacklistResultItem(item) {
  const row = createSearchResultItem(item, {
    showDeveloperActions: false,
    showPrimaryAction: false,
  });
  row.classList.add("blacklist-result-item");
  const body = row.querySelector(".search-result-body");
  if (body) {
    const audit = document.createElement("div");
    audit.className = "blacklist-result-audit";
    const rejectedAt = Number(item?.rejected_at || 0);
    const rejectedText = rejectedAt > 0 ? new Date(rejectedAt * 1000).toLocaleString() : "";
    audit.textContent = [
      rejectedText,
      String(item?.rejected_by || "").trim(),
      String(item?.reason_code || "").trim(),
    ].filter(Boolean).join(" · ");
    if (audit.textContent) {
      body.appendChild(audit);
    }
  }
  const snapshot = developerDeleteSnapshot(item);
  const actions = document.createElement("div");
  actions.className = "blacklist-result-actions";
  const releaseButton = document.createElement("button");
  releaseButton.type = "button";
  releaseButton.className = "toolbar-button ghost";
  releaseButton.dataset.devAction = "blacklist-release";
  releaseButton.dataset.item = JSON.stringify(snapshot);
  releaseButton.textContent = t("search.blacklistRelease");
  const restoreButton = document.createElement("button");
  restoreButton.type = "button";
  restoreButton.className = "next-button";
  restoreButton.dataset.devAction = "blacklist-release-restore";
  restoreButton.dataset.item = JSON.stringify(snapshot);
  restoreButton.textContent = t("search.blacklistReleaseRestore");
  actions.append(releaseButton, restoreButton);
  row.appendChild(actions);
  return row;
}

function renderBlacklistItems(container, items) {
  if (!container) {
    return;
  }
  container.innerHTML = "";
  container.classList.remove("hidden");
  if (!items.length) {
    const empty = document.createElement("div");
    empty.className = "search-empty";
    empty.textContent = state.blacklistLoading ? t("search.blacklistLoading") : t("search.blacklistEmpty");
    container.appendChild(empty);
    return;
  }
  items.forEach((item) => container.appendChild(createBlacklistResultItem(item)));
}

function ensureBlacklistView() {
  if (!elements.catalogAdvancedContent) {
    return null;
  }
  let view = elements.catalogAdvancedContent.querySelector("[data-blacklist-view]");
  if (view) {
    return view;
  }
  const restoreBackFocus = clearCatalogToolContent();
  view = document.createElement("div");
  view.className = "pending-review-browser blacklist-browser";
  view.dataset.blacklistView = "1";
  view.innerHTML = `
    <div class="pending-review-head">
      <div class="pending-review-title-block">
        <p class="section-tag" data-blacklist-eyebrow data-i18n="search.blacklistTag"></p>
        <h2 data-blacklist-title data-i18n="search.blacklistTitle"></h2>
      </div>
      <button type="button" class="toolbar-button" data-blacklist-refresh></button>
    </div>
    <form class="blacklist-search-form" data-blacklist-search>
      <input type="search" data-blacklist-query autocomplete="off">
      <button type="submit" class="next-button" data-blacklist-search-submit></button>
    </form>
    <div class="search-results pending-review-results hidden" data-blacklist-results></div>
    <p class="gatcha-message pending-review-message" data-blacklist-message role="status"></p>
    <div class="pending-review-actions blacklist-pagination">
      <button type="button" class="toolbar-button ghost" data-blacklist-previous></button>
      <button type="button" class="toolbar-button ghost" data-blacklist-next></button>
    </div>
  `;
  mountCatalogToolFrame(view, restoreBackFocus);
  return view;
}

function renderBlacklistView() {
  const view = ensureBlacklistView();
  if (!view) {
    return;
  }
  const eyebrow = view.querySelector("[data-blacklist-eyebrow]");
  const title = view.querySelector("[data-blacklist-title]");
  const refreshButton = view.querySelector("[data-blacklist-refresh]");
  const queryInput = view.querySelector("[data-blacklist-query]");
  const searchButton = view.querySelector("[data-blacklist-search-submit]");
  const results = view.querySelector("[data-blacklist-results]");
  const message = view.querySelector("[data-blacklist-message]");
  const previousButton = view.querySelector("[data-blacklist-previous]");
  const nextButton = view.querySelector("[data-blacklist-next]");
  if (eyebrow) eyebrow.textContent = t("search.blacklistTag");
  if (title) title.textContent = t("search.blacklistTitle");
  if (refreshButton) {
    refreshButton.textContent = t("search.blacklistRefresh");
    refreshButton.disabled = state.blacklistLoading;
    refreshButton.setAttribute("aria-busy", String(state.blacklistLoading));
  }
  if (queryInput && document.activeElement !== queryInput) {
    queryInput.value = state.blacklistQuery;
  }
  if (queryInput) queryInput.placeholder = t("search.blacklistSearchPlaceholder");
  if (searchButton) {
    searchButton.textContent = t("search.modalSearch");
    searchButton.disabled = state.blacklistLoading;
    searchButton.setAttribute("aria-busy", String(state.blacklistLoading));
  }
  renderBlacklistItems(results, state.blacklistItems);
  if (message) {
    const start = state.blacklistItems.length ? state.blacklistOffset + 1 : 0;
    const end = state.blacklistOffset + state.blacklistItems.length;
    message.textContent = state.blacklistError
      || (state.blacklistLoading ? t("search.blacklistLoading") : "")
      || state.blacklistMessage
      || (state.blacklistTotal ? t("search.blacklistFound", { start, end, total: state.blacklistTotal }) : "");
    message.classList.toggle("is-error", Boolean(state.blacklistError));
  }
  if (previousButton) {
    previousButton.textContent = t("search.blacklistPrevious");
    previousButton.disabled = state.blacklistLoading || state.blacklistOffset <= 0;
  }
  if (nextButton) {
    nextButton.textContent = t("search.blacklistNext");
    nextButton.disabled = state.blacklistLoading || !state.blacklistHasMore;
  }
}

async function loadBlacklistItems({ force = false, query = state.blacklistQuery, offset = state.blacklistOffset } = {}) {
  if (!state.developerMode || !state.bilikaraSecret) {
    state.blacklistItems = [];
    state.blacklistLoaded = false;
    state.blacklistError = t("search.reviewNeedDeveloper");
    renderBlacklistView();
    return;
  }
  if (!force && state.blacklistLoading) {
    return;
  }
  const seq = state.blacklistSeq + 1;
  state.blacklistSeq = seq;
  state.blacklistLoading = true;
  state.blacklistQuery = String(query || "").trim();
  state.blacklistOffset = Math.max(0, Number(offset) || 0);
  state.blacklistMessage = "";
  state.blacklistError = "";
  renderBlacklistView();
  try {
    const payload = await fetchBlacklistItems({
      query: state.blacklistQuery,
      offset: state.blacklistOffset,
      limit: state.blacklistLimit,
    });
    if (state.blacklistSeq !== seq) {
      return;
    }
    state.blacklistItems = Array.isArray(payload?.items) ? payload.items : [];
    state.blacklistTotal = Number(payload?.total || 0);
    state.blacklistHasMore = Boolean(payload?.has_more);
    state.blacklistLoaded = true;
  } catch (error) {
    if (state.blacklistSeq === seq) {
      state.blacklistItems = [];
      state.blacklistLoaded = false;
      state.blacklistError = error?.message || t("error.requestFailed");
    }
  } finally {
    if (state.blacklistSeq === seq) {
      state.blacklistLoading = false;
      renderBlacklistView();
    }
  }
}

const maintenanceJobDefinitions = [
  {
    job: "monthly-d1-refresh",
    titleKey: "maintenance.monthlyTitle",
    descriptionKey: "maintenance.monthlyDescription",
  },
  {
    job: "tagger-yomi",
    titleKey: "maintenance.taggerYomiTitle",
    descriptionKey: "maintenance.taggerYomiDescription",
  },
];

function boundedMaintenanceMessage(value, limit = 360) {
  return String(value || "").trim().slice(0, limit);
}

function renderMaintenanceView() {
  if (!elements.catalogAdvancedContent) {
    return;
  }
  const focusedJob = elements.catalogAdvancedContent.contains(document.activeElement)
    ? String(document.activeElement?.dataset?.maintenanceJob || "")
    : "";
  const scrollOwner = elements.catalogAdvancedContent.querySelector(".maintenance-browser .catalog-tool-scroll") || elements.catalogAdvancedView;
  const scrollTop = Math.max(0, Number(scrollOwner?.scrollTop || 0));
  const restoreBackFocus = clearCatalogToolContent();

  const view = document.createElement("section");
  view.className = "maintenance-browser";
  view.dataset.maintenanceView = "1";

  const heading = document.createElement("div");
  heading.className = "maintenance-browser-head";
  const title = document.createElement("h2");
  title.textContent = t("maintenance.title");
  const description = document.createElement("p");
  description.textContent = t("maintenance.description");
  heading.append(title, description);

  const jobs = document.createElement("div");
  jobs.className = "maintenance-job-list";
  maintenanceJobDefinitions.forEach((definition) => {
    const card = document.createElement("article");
    card.className = "maintenance-job-card";
    const copy = document.createElement("div");
    const jobTitle = document.createElement("h3");
    jobTitle.textContent = t(definition.titleKey);
    const jobDescription = document.createElement("p");
    jobDescription.textContent = t(definition.descriptionKey);
    copy.append(jobTitle, jobDescription);

    const button = document.createElement("button");
    button.type = "button";
    button.className = "next-button";
    button.dataset.maintenanceJob = definition.job;
    const isRunning = state.maintenanceJobRunning === definition.job;
    button.disabled = Boolean(state.maintenanceJobRunning);
    if (isRunning) {
      button.setAttribute("aria-busy", "true");
    } else {
      button.removeAttribute("aria-busy");
    }
    button.textContent = isRunning ? t("maintenance.starting") : t("maintenance.start");
    card.append(copy, button);
    jobs.appendChild(card);
  });

  const message = document.createElement("p");
  message.className = "gatcha-message maintenance-job-message";
  message.setAttribute("role", "status");
  message.setAttribute("aria-live", "polite");
  message.textContent = state.maintenanceJobError || state.maintenanceJobMessage;
  message.classList.toggle("is-error", Boolean(state.maintenanceJobError));
  view.append(heading, jobs, message);
  mountCatalogToolFrame(view, restoreBackFocus);
  view.querySelector(".catalog-tool-scroll").scrollTop = scrollTop;
  if (focusedJob) {
    view.querySelector(`[data-maintenance-job="${focusedJob}"]`)?.focus({ preventScroll: true });
  }
}

async function triggerMaintenanceJob(job) {
  if (state.maintenanceJobRunning || !state.developerMode || !state.bilikaraSecret) {
    return;
  }
  const definition = maintenanceJobDefinitions.find((item) => item.job === job);
  if (!definition) {
    return;
  }
  state.maintenanceJobRunning = job;
  state.maintenanceJobMessage = t("maintenance.starting");
  state.maintenanceJobError = "";
  renderMaintenanceView();
  try {
    const result = await apiPost("/api/admin-maintenance/trigger", {
      job,
      BILIKARA_ADMIN_SECRET: state.bilikaraSecret,
      requested_by: boundedMaintenanceMessage(
        selectedRequesterName() || developerModeRequesterName,
        120,
      ),
    });
    if (!state.developerMode || !state.bilikaraSecret) {
      return;
    }
    state.maintenanceJobMessage = boundedMaintenanceMessage(t("maintenance.started", {
      job: t(definition.titleKey),
      id: boundedMaintenanceMessage(result?.instance_id || "-", 120),
    }));
    state.maintenanceJobError = "";
  } catch (error) {
    if (state.developerMode && state.bilikaraSecret) {
      state.maintenanceJobError = boundedMaintenanceMessage(
        error?.message || t("error.requestFailed"),
      );
      state.maintenanceJobMessage = "";
    }
  } finally {
    state.maintenanceJobRunning = "";
    if (state.catalogAdvancedTool === "maintenance") {
      renderMaintenanceView();
      elements.catalogAdvancedContent
        ?.querySelector(`[data-maintenance-job="${job}"]`)
        ?.focus({ preventScroll: true });
    }
  }
}

function ensureCategoryBrowseView() {
  if (!elements.discoverCategoriesPanel) {
    return null;
  }
  let view = elements.discoverCategoriesPanel.querySelector("[data-category-browse-view]");
  if (view) {
    return view;
  }
  elements.discoverCategoriesPanel.textContent = "";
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
        <button type="submit" class="next-button" data-category-browse-submit></button>
      </form>
      <div class="category-browser-tabs" data-category-browser-tabs></div>
      <div class="search-results category-browser-results" data-category-browse-results></div>
      <p class="gatcha-message tag-browser-message" data-category-browse-message role="status"></p>
    </div>
  `;
  elements.discoverCategoriesPanel.appendChild(view);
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
    media.style.backgroundImage = `linear-gradient(135deg, rgba(0, 210, 255, 0.18), rgba(255, 102, 51, 0.14)), url("${category.coverUrl}")`;
  }
  const name = document.createElement("span");
  name.className = compact ? "category-browser-tab-name" : "category-browser-card-name";
  name.textContent = category.name;
  button.append(media, name);
  return button;
}

function createCategoryBrowseBackCard() {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "tag-browser-back";
  button.dataset.categoryBrowseBack = "";
  button.setAttribute("aria-label", t("common.back"));
  button.textContent = t("common.back");
  return button;
}

function renderCategoryBrowseView(appending = false) {
  const view = ensureCategoryBrowseView();
  if (!view) {
    return;
  }
  const categories = categoryBrowseDefinitions();
  const retainedCategory = selectedCategoryBrowseDefinition();
  const selected = state.categoryBrowseLevel === "detail" ? retainedCategory : null;
  const home = view.querySelector("[data-category-browser-home]");
  const detail = view.querySelector("[data-category-browser-detail]");
  const grid = view.querySelector("[data-category-browser-grid]");
  const tabs = view.querySelector("[data-category-browser-tabs]");
  const queryInput = view.querySelector("[data-category-browse-query]");
  const results = view.querySelector("[data-category-browse-results]");
  const message = view.querySelector("[data-category-browse-message]");

  home?.classList.toggle("hidden", Boolean(selected));
  detail?.classList.toggle("hidden", !selected);
  if (grid && !selected) {
    if (androidBrowseEnabled()) androidGridPages(grid, categories, "categories-home", (entries, _message, target) => {
      target.replaceChildren(...entries.map(category => createCategoryBrowseCard(category)));
    });
    else {
      grid.innerHTML = "";
      categories.forEach(category => grid.appendChild(createCategoryBrowseCard(category)));
    }
  }
  if (!selected) {
    window.BilikaraBrowseSearch?.reset(view.querySelector("[data-category-browse-search]"));
    return;
  }
  if (queryInput && document.activeElement !== queryInput) {
    queryInput.value = state.categoryBrowseQuery || "";
  }
  if (queryInput) {
    queryInput.placeholder = t("search.browseItemPlaceholder");
  }
  if (tabs && appending) {
    const active = tabs.querySelector(".active");
    if (active) active.disabled = state.categoryBrowseLoading;
  } else if (tabs) {
    tabs.innerHTML = "";
    const backButton = createCategoryBrowseBackCard();
    backButton.disabled = false;
    tabs.appendChild(backButton);
    categories.forEach((category) => {
      const tab = createCategoryBrowseCard(category, { compact: true });
      tab.classList.toggle("active", category.id === selected.id);
      tab.disabled = state.categoryBrowseLoading && category.id === selected.id;
      tabs.appendChild(tab);
    });
  }
  if (results) {
    renderDiscoverResultItems(results, state.categoryBrowseItems, state.categoryBrowseLoading ? t("search.browseLoading") : t("search.sharedNoResults"));
  }
  if (message) message.textContent = "";
  window.BilikaraBrowseSearch?.sync(view.querySelector("[data-category-browse-search]"), tabs, {
    key: selected.id, title: selected.name, query: state.categoryBrowseQuery,
    loading: state.categoryBrowseLoading, translate: t,
  });
}

async function loadCategoryBrowse({ categoryId = state.categoryBrowseSelectedId, query = state.categoryBrowseQuery, append = false } = {}) {
  const category = categoryBrowseDefinitions().find((entry) => entry.id === categoryId);
  if (!category) {
    state.categoryBrowseLevel = "home";
    state.categoryBrowseSelectedId = "";
    state.categoryBrowseItems = [];
    state.categoryBrowseOffset = 0;
    state.categoryBrowseHasMore = false;
    renderCategoryBrowseView();
    return;
  }
  const searchSeq = state.categoryBrowseSeq + 1;
  state.categoryBrowseSeq = searchSeq;
  state.categoryBrowseLevel = "detail";
  state.categoryBrowseSelectedId = category.id;
  state.categoryBrowseQuery = String(query || "").trim();
  state.categoryBrowseError = "";
  if (!append) {
    state.categoryBrowseItems = [];
    state.categoryBrowseOffset = 0;
    state.categoryBrowseHasMore = true;
    state.categoryBrowseMatchedCount = null;
    state.categoryBrowseLoaded = false;
    state.categoryBrowseScrollPositions.detail = 0;
  }
  state.categoryBrowseLoading = true;
  renderCategoryBrowseView(append);
  if (!append) restoreRequestScrollPosition();
  try {
    const data = await fetchD1CategoryBrowse({
      tags: category.tags,
      query: state.categoryBrowseQuery,
      offset: append ? state.categoryBrowseOffset : 0,
      limit: CATEGORY_BROWSE_PAGE_SIZE,
    });
    if (state.categoryBrowseSeq !== searchSeq) {
      return;
    }
    const nextItems = Array.isArray(data.items) ? data.items : [];
    state.categoryBrowseMatchedCount = Number.isSafeInteger(data.matched_count) && data.matched_count >= 0 ? data.matched_count : null;
    const previous = append ? state.categoryBrowseItems : [];
    state.categoryBrowseItems = mergeCategoryBrowseItems(previous, nextItems);
    state.categoryBrowseHasMore = Boolean(data.has_more);
    state.categoryBrowseOffset = Number(data.next_offset ?? (append ? state.categoryBrowseOffset + nextItems.length : nextItems.length)) || state.categoryBrowseItems.length;
    state.categoryBrowseLoaded = true;
  } catch (error) {
    if (state.categoryBrowseSeq === searchSeq) {
      state.categoryBrowseError = error.message;
      setAppMessage(error.message, true);
    }
  } finally {
    if (state.categoryBrowseSeq === searchSeq) {
      state.categoryBrowseLoading = false;
      state.categoryBrowseLoaded = true;
      renderCategoryBrowseView(append);
    }
  }
}

function maybeLoadMoreCategoryBrowse(scrollContainer) {
  if (
    state.categoryBrowseLevel !== "detail"
    || !state.categoryBrowseSelectedId
    || state.categoryBrowseLoading
    || !state.categoryBrowseHasMore
    || !scrollContainer
  ) {
    return;
  }
  const remaining = scrollContainer.scrollHeight - scrollContainer.scrollTop - scrollContainer.clientHeight;
  if (remaining <= Math.max(160, scrollContainer.clientHeight)) {
    loadCategoryBrowse({ append: true });
  }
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

const sourceRemovalEditors = new Map();
function sourceBrowseReady(source) {
  const editor = sourceRemovalEditors.get(source);
  return !(source === "uid" ? state.followBrowseLoading : state.favlistBrowseLoading)
    && !editor?.interacting && !editor?.pending;
}
function leaveSourceEditors() {
  for (const editor of sourceRemovalEditors.values()) editor?.leave();
}
function sourceRemovalEditor(source) {
  if (!sourceRemovalEditors.has(source)) {
    sourceRemovalEditors.set(source, window.BilikaraSourceRemoval?.create(
      source === "uid" ? elements.followUpGrid : elements.favlistGrid, {
        source, translate: t, reportError: message => setAppMessage(message, true),
        message: setAppMessage,
        bindHelp: info => bindHostContextualInfo(info, { actionHelp: false }),
        onIdle: () => window.BilikaraSourceStatus?.flush(source === "uid" ? "uids" : "favorites"),
        post: body => apiPost("/api/gatcha/sources/edit", body),
        reload: async () => {
          state.gatchaCandidate = null;
          renderGatchaWorkspace();
          if (source === "uid") {
            state.followBrowseRenderSignature = "";
            await loadFollowBrowse({ uid: state.followBrowseSelectedUid, query: state.followBrowseQuery, keepQuery: true });
          } else {
            state.favlistBrowseRenderSignature = "";
            await loadFavlistBrowse({ folderId: state.favlistBrowseSelectedFolderId, query: state.favlistBrowseQuery, keepQuery: true });
          }
        },
        refresh: () => source === "uid" ? renderFollowBrowse() : renderFavlistBrowse(),
        confirm: (editor, captured, message) => {
          openConfirm({type: "remove-sources", sourceEditor: editor, captured,
            message, anchorElement: editor.trashSlot, anchorSide: "above",
            primaryLabel: t("sources.removeSelected")});
          elements.confirmCancel.focus({preventScroll:true});
        },
        closeConfirmation: editor => {
          if (state.confirmIntent?.sourceEditor === editor) closeConfirm();
        },
        renderPage: (rows, message, container, editor) => renderHostSourceCardPage(container, rows, message, source, editor),
      },
    ));
  }
  return sourceRemovalEditors.get(source);
}

function renderHostSourceCardPage(container, rows, emptyText, source, editor) {
  const favorites = source === "favlist", nodes = [];
  for (const entry of rows) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = favorites ? "follow-up-button favlist-browse-button" : "follow-up-button";
    button.classList.toggle("source-card-placeholder", Boolean(entry.placeholder));
    button.dataset[favorites ? "folderId" : "uid"] = entry.id;
    button.title = entry.title;
    const name = document.createElement("span");
    name.className = favorites ? "follow-up-name favlist-browse-name" : "follow-up-name";
    name.textContent = entry.title;
    const count = document.createElement("span");
    count.className = favorites ? "follow-up-count favlist-browse-count" : "follow-up-count";
    count.textContent = entry.placeholder ? "" : t(favorites ? "favlist.mediaCount" : "follow.countSongs", {
      count: Number((favorites ? entry.media_count : entry.count) || entry.count || 0),
    });
    button.append(name, count);
    if (entry.avatar_url) {
      const avatar = document.createElement("img");
      avatar.className = "follow-up-avatar";
      avatar.alt = ""; avatar.loading = "lazy"; avatar.referrerPolicy = "no-referrer";
      avatar.src = entry.avatar_url; button.append(avatar);
    }
    window.BilikaraSourceStatus?.syncCard(button, state.data?.gatcha, t);
    button.dataset.contentSignature = JSON.stringify([entry.id, entry.title, entry.placeholder,
      entry.avatar_url, count.textContent, state.language,
      window.BilikaraSourceStatus.sourceState(state.data?.gatcha, favorites ? {folderId:entry.id} : {uid:entry.id})]);
    nodes.push(editor?.card(button, entry) || button);
  }
  if (!nodes.length) {
    const empty = document.createElement("div"); empty.className = "search-empty";
    empty.textContent = emptyText; nodes.push(empty);
  }
  // Keep capture, focus and unchanged card nodes through progress-only snapshots.
  for (const node of [...container.children]) if (!nodes.includes(node)) node.remove();
  nodes.forEach((node, index) => {
    if (container.children[index] !== node) container.insertBefore(node, container.children[index] || null);
  });
}

function updateHostSourceEditor(source, entries, data, {loading, detail, filter, emptyText}) {
  const editor = sourceRemovalEditor(source);
  const records = entries.map(entry => ({...entry,
    id:String(source === "uid" ? entry.uid : entry.id),
    placeholder:Boolean(entry.placeholder),
    title:source === "uid" ? followOwnerDisplayName(entry)
      : String(entry.title || (entry.placeholder ? t("favlist.folder") + " " + entry.folder_id : entry.id || t("favlist.folder"))),
  }));
  editor?.update({records, version:data?.source_order_version, editable:data?.source_order_editable,
    editRevision:state.data?.gatcha?.source_edit_revisions?.[source === "uid" ? "uids" : "favorites"],
    count:data?.source_order_count, loading,
    active:!detail && state.requestSubview === "sources"
      && state.sourcesMode === (source === "uid" ? "uids" : "favorites")
      && state.activeHostWorkspace === "request", filter, language:state.language, emptyText});
}

function renderFollowBrowse() {
  if (!elements.followUpGrid || !elements.followSongResults) {
    return;
  }
  const owners = Array.isArray(state.followBrowseData?.owners) ? state.followBrowseData.owners : [];
  const items = Array.isArray(state.followBrowseData?.items) ? state.followBrowseData.items : [];
  const hasSelectedUid = Boolean(state.followBrowseSelectedUid);
  elements.modalFollowUidForm?.closest(".source-action-row")?.classList.toggle("hidden", hasSelectedUid);
  const placeholders = window.BilikaraSourceStatus?.queuedSources?.(state.data?.gatcha, "uids",
    owners.map((owner) => owner?.uid)) || [];
  elements.sourcesFollowedScroll?.classList.toggle("is-detail-view", hasSelectedUid);
  const signature = JSON.stringify({
    loading: state.followBrowseLoading,
    selected: state.followBrowseSelectedUid,
    sourceState: window.BilikaraSourceStatus.sourceState(state.data?.gatcha, {uid: state.followBrowseSelectedUid}),
    owners,
    editorState: [state.followBrowseData?.source_order_version, state.followBrowseData?.source_order_editable],
    placeholders,
    items,
    language: state.language,
    query: state.followBrowseQuery,
  });
  updateHostSourceEditor("uid", [...placeholders, ...owners], state.followBrowseData, {
    loading:state.followBrowseLoading, detail:hasSelectedUid, filter:state.followBrowseQuery,
    emptyText:state.followBrowseLoading ? t("follow.loadingOwners") : t("follow.noOwners"),
  });
  if (signature === state.followBrowseRenderSignature) {
    return;
  }
  state.followBrowseRenderSignature = signature;

  elements.followUpListView?.classList.toggle("hidden", hasSelectedUid);
  elements.followUpItemsView?.classList.toggle("hidden", !hasSelectedUid);

  if (!hasSelectedUid) {
    window.BilikaraBrowseSearch?.reset(elements.followSearchForm);
    elements.followSongResults.innerHTML = "";
    setFollowBrowseMessage("");
    return;
  }

  const owner = selectedFollowOwner();
  if (elements.followBrowseAvatar) {
    const avatarUrl = String(owner?.avatar_url || "").trim();
    elements.followBrowseAvatar.classList.toggle("hidden", !avatarUrl);
    if (avatarUrl) {
      elements.followBrowseAvatar.src = avatarUrl;
    } else {
      elements.followBrowseAvatar.removeAttribute("src");
    }
  }
  if (elements.followBrowseTitle) {
    elements.followBrowseTitle.textContent = followOwnerDisplayName(owner) || `UID ${state.followBrowseSelectedUid}`;
  }
  if (elements.followBrowseCount) {
    const totalCount = Number(owner?.count || items.length || 0);
    elements.followBrowseCount.textContent = t("follow.itemCount", { shown: items.length, total: totalCount });
  }
  renderSearchResultItems(
    elements.followSongResults,
    items,
    state.followBrowseLoading ? t("follow.loadingItems") : window.BilikaraSourceStatus.emptyText(state.data?.gatcha, {uid: state.followBrowseSelectedUid}, t, t("follow.noItems")),
  );
  setFollowBrowseMessage("");
  window.BilikaraBrowseSearch?.sync(elements.followSearchForm,
    elements.followUpItemsView.querySelector(".follow-browser-head"), {
      key:state.followBrowseSelectedUid, title:elements.followBrowseTitle.textContent,
      query:state.followBrowseQuery, loading:state.followBrowseLoading, translate:t,
    });
}

async function loadFollowBrowse({ uid = state.followBrowseSelectedUid, query = "", keepQuery = false } = {}) {
  const seq = state.followBrowseSeq + 1;
  state.followBrowseSeq = seq;
  state.followBrowseLoading = true;
  state.followBrowseSelectedUid = String(uid || "").trim();
  state.followBrowseQuery = String(query || "");
  renderFollowBrowse();
  try {
    const nextData = await fetchGatchaBrowse(state.followBrowseSelectedUid, query);
    if (state.followBrowseSeq !== seq) {
      return;
    }
    state.followBrowseData = nextData;
    state.followBrowseSelectedUid = String(nextData.selected_uid ?? state.followBrowseSelectedUid ?? "");
    if (!keepQuery && elements.followSearchQuery) {
      elements.followSearchQuery.value = String(nextData.query || "");
    }
  } catch (error) {
    if (state.followBrowseSeq === seq) {
      setFollowBrowseMessage("");
      setAppMessage(error.message, true);
    }
  } finally {
    if (state.followBrowseSeq === seq) {
      state.followBrowseLoading = false;
      renderFollowBrowse();
      window.BilikaraSourceStatus?.flush("uids");
    }
  }
}

async function refreshFollowBrowseAfterGatchaUidAdd(uid = "") {
  state.followBrowseRenderSignature = "";
  const currentUid = String(state.followBrowseSelectedUid || "").trim();
  // Keep the owner list visible after a pull. Entering the newly added owner
  // here made refreshed cards appear stale until the user navigated back.
  void uid;
  await loadFollowBrowse({ uid: currentUid, query: "", keepQuery: false });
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
  const items = Array.isArray(state.favlistBrowseData?.items) ? state.favlistBrowseData.items : [];
  elements.sourcesFavoritesScroll?.classList.toggle("is-detail-view", Boolean(state.favlistBrowseSelectedFolderId));
  elements.modalFavlistPullForm?.closest(".source-action-row")?.classList.toggle("hidden", Boolean(state.favlistBrowseSelectedFolderId));
  const placeholders = window.BilikaraSourceStatus?.queuedSources?.(state.data?.gatcha, "favorites",
    folders.map((folder) => folder?.folder_id || folder?.id)) || [];
  const signature = JSON.stringify({
    loading: state.favlistBrowseLoading,
    selected: state.favlistBrowseSelectedFolderId,
    sourceState: window.BilikaraSourceStatus.sourceState(state.data?.gatcha, {folderId: state.favlistBrowseSelectedFolderId}),
    folders,
    editorState: [state.favlistBrowseData?.source_order_version, state.favlistBrowseData?.source_order_editable],
    placeholders,
    items,
    language: state.language,
    query: state.favlistBrowseQuery,
  });
  updateHostSourceEditor("favlist", [...placeholders, ...folders], state.favlistBrowseData, {
    loading:state.favlistBrowseLoading, detail:Boolean(state.favlistBrowseSelectedFolderId), filter:state.favlistBrowseQuery,
    emptyText:state.favlistBrowseLoading ? t("favlist.loadingFolders") : t("favlist.noBrowseFolders"),
  });
  if (signature === state.favlistBrowseRenderSignature) {
    return;
  }
  state.favlistBrowseRenderSignature = signature;

  const hasSelectedFolder = Boolean(state.favlistBrowseSelectedFolderId);
  elements.favlistListView?.classList.toggle("hidden", hasSelectedFolder);
  elements.favlistItemsView?.classList.toggle("hidden", !hasSelectedFolder);

  if (!hasSelectedFolder) {
    window.BilikaraBrowseSearch?.reset(elements.favlistSearchForm);
    elements.favlistSongResults.innerHTML = "";
    setFavlistBrowseMessage("");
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
    const totalCount = Number(folder?.media_count || folder?.count || items.length || 0);
    elements.favlistBrowseCount.textContent = t("follow.itemCount", { shown: items.length, total: totalCount });
  }
  renderSearchResultItems(
    elements.favlistSongResults,
    items,
    state.favlistBrowseLoading ? t("favlist.loadingItems") : window.BilikaraSourceStatus.emptyText(state.data?.gatcha, {folderId: state.favlistBrowseSelectedFolderId}, t, t("favlist.noItems")),
  );
  setFavlistBrowseMessage("");
  window.BilikaraBrowseSearch?.sync(elements.favlistSearchForm,
    elements.favlistItemsView.querySelector(".follow-browser-head"), {
      key: state.favlistBrowseSelectedFolderId, title: elements.favlistBrowseTitle.textContent,
      query: state.favlistBrowseQuery, loading: state.favlistBrowseLoading, translate: t,
    });
}

async function loadFavlistBrowse({
  folderId = state.favlistBrowseSelectedFolderId,
  query = "",
  keepQuery = false,
} = {}) {
  const seq = state.favlistBrowseSeq + 1;
  state.favlistBrowseSeq = seq;
  state.favlistBrowseLoading = true;
  state.favlistBrowseSelectedFolderId = String(folderId || "").trim();
  state.favlistBrowseQuery = String(query || "");
  renderFavlistBrowse();
  let caughtError = null;
  try {
    const nextData = await fetchGatchaFavlistBrowse(state.favlistBrowseSelectedFolderId, query);
    if (state.favlistBrowseSeq !== seq) {
      return;
    }
    state.favlistBrowseData = nextData;
    state.favlistBrowseSelectedFolderId = window.BilikaraSourceStatus.selectedFolderId(
      state.data?.gatcha, nextData.selected_folder_id, state.favlistBrowseSelectedFolderId);
    if (!keepQuery && elements.favlistSearchQuery) {
      elements.favlistSearchQuery.value = String(nextData.query || "");
    }
  } catch (error) {
    if (state.favlistBrowseSeq === seq) {
      caughtError = error;
    }
  } finally {
    if (state.favlistBrowseSeq === seq) {
      state.favlistBrowseLoading = false;
      renderFavlistBrowse();
      window.BilikaraSourceStatus?.flush("favorites");
      if (caughtError) {
        setFavlistBrowseMessage("");
        setAppMessage(caughtError.message, true);
      }
    }
  }
}

async function refreshFavlistBrowseAfterPull() {
  if (!state.favlistBrowseData) {
    return;
  }
  state.favlistBrowseRenderSignature = "";
  await loadFavlistBrowse({
    folderId: state.favlistBrowseSelectedFolderId,
    query: String(elements.favlistSearchQuery?.value || "").trim(),
    keepQuery: true,
  });
}

function scheduleFavlistBrowseReloadFromState(previousSnapshot, nextSnapshot) {
  const previousUpdatedAt = Number(previousSnapshot?.gatcha_favlist_updated_at || 0);
  const nextUpdatedAt = Number(nextSnapshot?.gatcha_favlist_updated_at || 0);
  if (!state.favlistBrowseData || !nextUpdatedAt || nextUpdatedAt <= previousUpdatedAt) {
    return;
  }
  window.BilikaraSourceStatus?.queueReload("favorites", () => sourceBrowseReady("favlist"), refreshFavlistBrowseAfterPull);
}

async function previewGatchaUidAddFromInput(input, {
  messageTarget = "gatcha",
  anchor = elements.modalAddFollowUidButton,
  event = null,
} = {}) {
  const uid = String(input?.value || "").trim();
  if (!uid) {
    setGatchaUidFlowMessage(messageTarget, t("gatcha.uidRequired"), true);
    return;
  }

  if (gatchaSourceBusy()) {
    setGatchaUidFlowMessage(messageTarget, gatchaTaskBusyMessage(), true);
    renderGatchaUidFace();
    return;
  }

  state.gatchaUidSaving = true;
  renderGatchaUidFace();
  setGatchaUidFlowLoadingMessage(messageTarget, t("gatcha.checkingUid"));
  try {
    const preview = await previewGatchaUid(uid);
    const ownerName = preview?.name || `UID ${preview?.uid || uid}`;
    const confirmKey = preview?.cache_mode === "incremental" ? "gatcha.confirmPullLatest" : "gatcha.confirmPullAll";
    const followedPrefix = preview?.already_followed ? t("gatcha.alreadyFollowedPrefix") : "";
    const point = anchorPointForEvent(event || {}, anchor || input);
    openConfirm({
      type: "gatcha-uid-add",
      uid: preview?.uid || uid,
      name: ownerName,
      message: t(confirmKey, { owner: ownerName }),
      messageTarget,
      clearInputId: input?.id || "",
      ...point,
    });
    setGatchaUidFlowMessage(messageTarget, t("gatcha.detectedOwner", { prefix: followedPrefix, owner: ownerName }));
  } catch (error) {
    setGatchaUidFlowMessage(messageTarget, error.message, true);
  } finally {
    state.gatchaUidSaving = false;
    renderGatchaUidFace();
  }
}

async function previewGatchaFavlistFromInput(input, {
  messageTarget = "gatcha",
  modalSource = "gatcha",
} = {}) {
  const uid = String(input?.value || "").trim();
  if (!uid) {
    setGatchaUidFlowMessage(messageTarget, t("gatcha.uidRequired"), true);
    return;
  }

  if (gatchaSourceBusy()) {
    setGatchaUidFlowMessage(messageTarget, gatchaTaskBusyMessage(), true);
    renderGatchaUidFace();
    return;
  }

  state.gatchaFavlistSaving = true;
  renderGatchaUidFace();
  setGatchaUidFlowLoadingMessage(messageTarget, t("gatcha.readingFavlists"));
  try {
    const result = await previewGatchaFavlist(uid);
    openGatchaFavlistModal(result?.uid || uid, result, { messageTarget: modalSource });
    setGatchaUidFlowMessage(messageTarget, t("gatcha.chooseFavlists"));
  } catch (error) {
    setGatchaUidFlowMessage(messageTarget, error.message, true);
  } finally {
    state.gatchaFavlistSaving = false;
    renderGatchaUidFace();
  }
}

function normalizedGatchaView(value) {
  const candidate = String(value || "").trim().toLowerCase();
  return ["idle", "drawing", "candidate", "error"].includes(candidate)
    ? candidate
    : "idle";
}

function setGatchaControlVisibility(control, visible) {
  if (!control) {
    return;
  }
  control.hidden = !visible;
  control.inert = !visible;
  control.setAttribute("aria-hidden", String(!visible));
}

function renderGatchaWorkspace() {
  let view = normalizedGatchaView(state.gatchaView);
  if (state.gatchaDrawBusy) {
    view = "drawing";
  } else if (view === "candidate" && !state.gatchaCandidate) {
    view = state.gatchaDrawError ? "error" : "idle";
  }
  state.gatchaView = view;

  elements.gatchaStateViews?.forEach((panel) => {
    const visible = panel.dataset.gatchaView === view;
    panel.hidden = !visible;
    panel.inert = !visible;
    panel.setAttribute("aria-hidden", String(!visible));
  });
  if (elements.gatchaCandidateTitle) {
    elements.gatchaCandidateTitle.textContent = state.gatchaCandidate?.title || t("gatcha.titleLoading");
  }
  if (document.documentElement?.dataset?.nativeHost === "true" && elements.gatchaCandidateCard) {
    const container = elements.gatchaCandidateCard;
    const candidate = state.gatchaCandidate;
    container.hidden = !candidate;
    elements.gatchaCandidateTitle.hidden = Boolean(candidate);
    // Reuse search's safe metadata renderer, without a second add button or
    // reloading the same cover on each playback/SSE state update.
    if (!candidate) container.replaceChildren();
    else if (searchResultItemByElement.get(container.firstElementChild) !== candidate
      || container.lang !== document.documentElement.lang) {
      container.lang = document.documentElement.lang;
      container.replaceChildren(createSearchResultItem(candidate, {
        showPrimaryAction: false, showDeveloperActions: false,
      }));
    }
  }
  if (elements.gatchaMessage) {
    elements.gatchaMessage.textContent = state.gatchaMessage || "";
    elements.gatchaMessage.classList.toggle("is-error", Boolean(state.gatchaMessageIsError));
  }

  const loggedIn = Boolean(
    state.data?.bbdown?.login?.logged_in || state.data?.bbdown?.logged_in,
  );
  const sessionUsersAvailable = Array.isArray(state.data?.session_users)
    && state.data.session_users.length > 0;
  if (elements.gatchaPrerequisiteNotices) {
    elements.gatchaPrerequisiteNotices.hidden = loggedIn && sessionUsersAvailable;
  }
  if (elements.gatchaLoginNotice) {
    elements.gatchaLoginNotice.hidden = loggedIn;
  }
  if (elements.gatchaSessionUserNotice) {
    elements.gatchaSessionUserNotice.hidden = sessionUsersAvailable;
  }

  const drawingWithRetry = state.gatchaDrawBusy
    && state.gatchaDrawControlId === "gatcha-retry-button";
  setGatchaControlVisibility(
    elements.gatchaButton,
    view === "idle" || (view === "drawing" && !drawingWithRetry),
  );
  setGatchaControlVisibility(elements.gatchaConfirmButton, view === "candidate");
  setGatchaControlVisibility(
    elements.gatchaRetryButton,
    view === "candidate" || view === "error" || drawingWithRetry,
  );

  const drawingControl = drawingWithRetry ? elements.gatchaRetryButton : elements.gatchaButton;
  [elements.gatchaButton, elements.gatchaRetryButton].forEach((button) => {
    if (!button) {
      return;
    }
    const busy = state.gatchaDrawBusy && button === drawingControl;
    button.disabled = state.gatchaDrawBusy || !loggedIn;
    button.textContent = busy
      ? t("gatcha.drawing")
      : t(button === elements.gatchaRetryButton ? "gatcha.retry" : "gatcha.title");
    if (busy) {
      button.setAttribute("aria-busy", "true");
    } else {
      button.removeAttribute("aria-busy");
    }
  });
  if (elements.gatchaConfirmButton) {
    elements.gatchaConfirmButton.disabled = state.gatchaRequestBusy;
    elements.gatchaConfirmButton.textContent = state.gatchaRequestBusy
      ? t("search.adding")
      : t("gatcha.confirm");
    if (state.gatchaRequestBusy) {
      elements.gatchaConfirmButton.setAttribute("aria-busy", "true");
    } else {
      elements.gatchaConfirmButton.removeAttribute("aria-busy");
    }
  }
}

function clearAcceptedGatchaCandidate({ focusDraw = true } = {}) {
  state.gatchaCandidate = null;
  state.gatchaView = "idle";
  state.gatchaDrawError = "";
  renderGatchaWorkspace();
  if (
    focusDraw
    && state.activeHostWorkspace === "random"
    && elements.gatchaButton?.isConnected
  ) {
    elements.gatchaButton.focus({ preventScroll: true });
  }
}

async function handleGatchaDraw(event = null) {
  const loggedIn = Boolean(
    state.data?.bbdown?.login?.logged_in || state.data?.bbdown?.logged_in,
  );
  if (state.gatchaDrawBusy || !loggedIn) {
    renderGatchaWorkspace();
    return false;
  }
  const control = event?.currentTarget === elements.gatchaRetryButton
    ? elements.gatchaRetryButton
    : elements.gatchaButton;
  const idleLabel = control?.textContent || "";
  const drawSequence = state.gatchaDrawSequence + 1;
  state.gatchaDrawSequence = drawSequence;
  state.gatchaDrawControlId = control?.id || "gatcha-button";
  state.gatchaDrawBusy = true;
  state.gatchaView = "drawing";
  state.gatchaDrawError = "";
  setGatchaMessage(t("gatcha.drawing"));
  renderGatchaWorkspace();
  try {
    const response = await fetchHostApi(`/api/gatcha/candidate?${new URLSearchParams({ requester_name: selectedRequesterName() })}`, { headers: clientHeaders() });
    const payload = await response.json();
    if (state.gatchaDrawSequence !== drawSequence) {
      return false;
    }
    if (!response.ok || !payload.ok) {
      throw new Error(localizedApiMessage(payload.error) || t("gatcha.drawFailed"));
    }

    state.gatchaCandidate = payload.data;
    state.gatchaView = "candidate";
    state.gatchaDrawError = "";
    setGatchaMessage(window.BilikaraCatalogCategories?.shrinkMessage?.(payload.data, t)
      ?? (payload.data.catalog_stale ? t("gatcha.catalogStale") : ""));
    return true;
  } catch (error) {
    if (state.gatchaDrawSequence === drawSequence) {
      state.gatchaView = "error";
      state.gatchaDrawError = error.message;
      setGatchaMessage(error.message, true);
    }
    return false;
  } finally {
    if (state.gatchaDrawSequence === drawSequence) {
      state.gatchaDrawBusy = false;
      renderGatchaWorkspace();
      if (control) {
        control.textContent = idleLabel;
      }
    }
  }
}

function setGatchaMessage(message, isError = false) {
  if (isError && requiresSessionUsers(message)) {
    showSessionUsersRequiredToast();
    message = "";
    isError = false;
  }
  state.gatchaMessage = message || "";
  state.gatchaMessageIsError = Boolean(isError);
  if (elements.gatchaMessage) {
    elements.gatchaMessage.textContent = state.gatchaMessage;
    elements.gatchaMessage.classList.toggle("is-error", state.gatchaMessageIsError);
  }
}

function setFollowBrowseMessage(message, isError = false) {
  if (!elements.followBrowseMessage) {
    return;
  }
  elements.followBrowseMessage.textContent = message || "";
  elements.followBrowseMessage.classList.toggle("is-error", Boolean(isError));
}

function setFavlistBrowseMessage(message, isError = false) {
  if (!elements.favlistBrowseMessage) {
    return;
  }
  elements.favlistBrowseMessage.textContent = message || elements.favlistBrowseMessage.dataset.sharingResult || "";
  elements.favlistBrowseMessage.classList.toggle("is-error", Boolean(isError));
}

function setSharedSearchMessage(message, isError = false) {
  if (!elements.sharedSearchMessage) {
    return;
  }
  elements.sharedSearchMessage.textContent = message || "";
  elements.sharedSearchMessage.classList.toggle("is-error", Boolean(isError));
}

function localizedCacheMessage(message, cacheStatus = "") {
  let raw = String(message || "").trim();
  if (raw.includes("\n")) {
    raw = raw.split("\n")[0].trim();
  }
  const loginRequired = raw.match(/(BBDown|DownKyi\/aria2c) 下载需要登录 Bilibili/);
  if (loginRequired) return t("cache.downloadLoginRequired", { source: loginRequired[1] });
  const status = String(cacheStatus || "").trim();
  if (!raw) {
    return "";
  }
  if (raw === "已缓存" || raw === "缓存已完成" || raw.includes("缓存完成")) {
    return t("cache.ready");
  }
  if (raw === "等待缓存" || raw === "等待缓存队列" || raw.includes("等待优先缓存")) {
    return t("status.pendingCache");
  }
  if (raw === "正在校验缓存") {
    return t("status.checking");
  }
  const progressMatch = raw.match(/^缓存中\s*([0-9.]+)%$/);
  if (progressMatch) {
    return `${t("status.caching")} ${progressMatch[1]}%`;
  }
  if (raw.startsWith("缓存失败:")) {
    const detail = raw.slice("缓存失败:".length).trim();
    return detail ? `${t("cache.failed")}: ${detail}` : t("cache.failed");
  }
  if (raw.includes("开始缓存视频") || raw.includes("正在缓存")) {
    return t("cache.caching");
  }
  if (status === "failed" && raw === "缓存失败") {
    return t("cache.failed");
  }
  let localized = raw;
  if (localized.includes("视频轨")) {
    localized = localized.replace(/视频轨/g, t("cache.videoTrack"));
  }
  if (localized.includes("音轨")) {
    localized = localized.replace(/音轨/g, t("cache.audioTrack"));
  }
  if (localized.includes("（校验中）") || localized.includes("(校验中)")) {
    localized = localized.replace(/（校验中）|\(校验中\)/g, `(${t("status.validating")})`);
  } else if (localized === "校验中") {
    localized = t("status.validating");
  }
  if (localized !== raw) {
    return localized;
  }
  return raw;
}

function localizedCacheMessageLines(message, cacheStatus = "") {
  const lines = String(message || "")
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  if (!lines.length) {
    return "";
  }
  return lines
    .map((line) => localizedCacheMessage(line, cacheStatus) || line)
    .join("\n");
}

function setGatchaUidInlineMessage(message, isError = false) {
  const normalizedMessage = String(message || "");
  if (elements.gatchaUidMessage) {
    elements.gatchaUidMessage.textContent = normalizedMessage;
    elements.gatchaUidMessage.classList.toggle("is-error", Boolean(isError));
  }
}

function setGatchaUidMessage(message, isError = false) {
  const normalizedMessage = String(message || "");
  setGatchaUidInlineMessage("");
  const toastSignature = JSON.stringify({ message: normalizedMessage, isError: Boolean(isError) });
  if (!normalizedMessage) {
    state.gatchaUidLastToastSignature = "";
    return;
  }
  if (toastSignature !== state.gatchaUidLastToastSignature) {
    state.gatchaUidLastToastSignature = toastSignature;
    setAppMessage(normalizedMessage, isError);
  }
}

function setGatchaUidFlowMessage(target, message, isError = false) {
  if (target === "follow-modal") {
    setFollowBrowseMessage("");
    setAppMessage(message, isError);
    return;
  }
  if (target === "favlist-modal") {
    setFavlistBrowseMessage("");
    setAppMessage(message, isError);
    return;
  }
  setGatchaUidMessage(message, isError);
}

function setGatchaUidFlowLoadingMessage(target, message) {
  if (target === "follow-modal") {
    setFollowBrowseMessage(message);
    return;
  }
  if (target === "favlist-modal") {
    setFavlistBrowseMessage(message);
    return;
  }
  setGatchaUidInlineMessage(message);
}

function clearGatchaUidFlowInput(inputId) {
  const input = inputId ? document.getElementById(inputId) : null;
  if (input instanceof HTMLInputElement) {
    input.value = "";
  }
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
    const detail = task.last_error ? `${message} ${task.last_error}` : message;
    if (!window.BilikaraSourceStatus.showSharingResult(elements.favlistBrowseMessage, detail, task.last_result, t)) {
      setGatchaUidMessage(detail, status !== "success");
    }
  }
  // Each committed source becomes visible while the rest of the batch runs.
  if ((completed || changedSources.includes("uids")) && (state.followBrowseData || state.followBrowseLoading)) window.BilikaraSourceStatus?.queueReload("uids", () => sourceBrowseReady("uid"), () => {
    state.followBrowseRenderSignature = "";
    void loadFollowBrowse({
      uid: state.followBrowseSelectedUid,
      query: state.followBrowseQuery,
      keepQuery: true,
    });
  });
  if ((completed || changedSources.includes("favorites")) && (state.favlistBrowseData || state.favlistBrowseLoading)) window.BilikaraSourceStatus?.queueReload("favorites", () => sourceBrowseReady("favlist"), () => {
    state.favlistBrowseRenderSignature = "";
    void loadFavlistBrowse({
      folderId: state.favlistBrowseSelectedFolderId,
      query: state.favlistBrowseQuery,
      keepQuery: true,
    });
  });
}

function renderGatchaUidFace() {
  syncGatchaTaskTerminalMessage();
  window.BilikaraSourceStatus?.sync([document.getElementById("request-sources-uids"), document.getElementById("request-sources-favorites")], {
    task:state.data?.gatcha, loading:state.gatchaUidSaving || state.gatchaFavlistSaving || state.gatchaRefreshSaving, translate:t,
  });
  const taskBusy = gatchaTaskBusy();
  const sourceBusy = gatchaSourceBusy();
  const signature = JSON.stringify({
    saving: state.gatchaUidSaving,
    refreshing: state.gatchaRefreshSaving,
    favlistSaving: state.gatchaFavlistSaving,
    taskBusy,
    taskMessage: gatchaTaskBusyMessage(),
    taskLastStatus: state.data?.gatcha?.last_status || "",
    taskLastUpdatedAt: state.data?.gatcha?.last_updated_at || 0,
    language: state.language,
  });
  if (signature === state.gatchaUidFaceRenderSignature) {
    return;
  }
  state.gatchaUidFaceRenderSignature = signature;
  if (state.gatchaFavlistIntent) {
    setTextContent(document.getElementById("gatcha-favlist-count"), t("favlist.folderCount", {count:state.gatchaFavlistIntent.folders.length}));
  }

  setTextContent(elements.gatchaTag, t("gatcha.tag"));
  setTextContent(elements.gatchaTitle, t("gatcha.title"));
  if (elements.gatchaConfirmButton && !elements.gatchaConfirmButton.disabled) {
    elements.gatchaConfirmButton.textContent = t("gatcha.confirm");
  }
  if (elements.modalFollowUidInput) {
    elements.modalFollowUidInput.disabled = state.gatchaUidSaving || sourceBusy;
  }
  if (elements.modalFavlistUidInput) {
    elements.modalFavlistUidInput.disabled = state.gatchaFavlistSaving || sourceBusy;
  }
  if (elements.modalAddFollowUidButton) {
    elements.modalAddFollowUidButton.disabled = state.gatchaUidSaving || sourceBusy;
    window.BilikaraSourceStatus.setBusy(elements.modalAddFollowUidButton, state.gatchaUidSaving || sourceBusy);
    elements.modalAddFollowUidButton.textContent = state.gatchaUidSaving ? t("gatcha.adding") : t("gatcha.add");
  }
  if (elements.refreshGatchaCacheButton) {
    elements.refreshGatchaCacheButton.disabled = state.gatchaRefreshSaving || taskBusy;
    window.BilikaraSourceStatus.setBusy(elements.refreshGatchaCacheButton, state.gatchaRefreshSaving || taskBusy);
    elements.refreshGatchaCacheButton.textContent = state.gatchaRefreshSaving ? t("gatcha.refreshing") : t("gatcha.refresh");
  }
  if (elements.modalPullFavlistButton) {
    elements.modalPullFavlistButton.disabled = state.gatchaFavlistSaving || sourceBusy;
    window.BilikaraSourceStatus.setBusy(elements.modalPullFavlistButton, state.gatchaFavlistSaving || sourceBusy);
    elements.modalPullFavlistButton.textContent = state.gatchaFavlistSaving ? t("gatcha.pulling") : t("gatcha.pullFavlist");
  }
  if (taskBusy) {
    if (elements.refreshGatchaCacheButton) {
      elements.refreshGatchaCacheButton.textContent = t("gatcha.pulling");
    }
    if (sourceBusy && elements.modalAddFollowUidButton) {
      elements.modalAddFollowUidButton.textContent = t("gatcha.pulling");
    }
    if (sourceBusy && elements.modalPullFavlistButton) {
      elements.modalPullFavlistButton.textContent = t("gatcha.pulling");
    }
  }
}

function disconnectClient() {
  if (state.disconnectSent) {
    return;
  }
  state.disconnectSent = true;
  const body = JSON.stringify({ client_id: state.clientId });
  if (navigator.sendBeacon) {
    const blob = new Blob([body], { type: "application/json" });
    navigator.sendBeacon("/api/client/disconnect", blob);
    return;
  }
  fetchHostApi("/api/client/disconnect", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body,
    keepalive: true,
  }).catch(() => {});
}

function render() {
  if (state.desktopClosing) return;
  window.BilikaraUserSync?.sync();
  window.BilikaraAnnouncements?.sync();
  const sessionChoicePending = window.BilikaraNativeSession?.syncSessionChoice();
  const data = state.data;
  if (!data) {
    return;
  }
  // Runtime preferences and LAN invitations do not depend on the restored
  // session. Keep them visible while Rust waits for the Host's choice, without
  // mounting its player or rendering the unresolved queue/roster.
  const networkTools = document.getElementById("host-network-tools");
  if (networkTools) networkTools.hidden = !Number.isSafeInteger(data.network?.generation) || state.networkRefreshUnsupported;
  window.BilikaraPureK?.sync(data.purek);
  syncMediaOutputComponents();
  renderCacheSettings(data.bbdown, data.ffmpeg, data.cache_policy);
  window.BilikaraDefaultAudioTrack?.sync(data.player_settings);
  renderEarMonitorHostSetting();
  renderRemoteAccess(data.remote_access);
  if (sessionChoicePending) return;
  if (window.BilikaraPresentationFeedback) renderPresentationFeedback();

  const currentItem = data.current_item;
  const currentTitle = currentItem ? currentItem.display_title : t("player.noSong");
  if (currentTitle !== state.currentTitleRenderSignature) {
    state.currentTitleRenderSignature = currentTitle;
    setTextContent(elements.currentTitleText || elements.currentTitle, currentTitle);
    schedulePersistentStageMeasurement();
  }
  renderListHeader(data.playlist, data.history || []);
  renderRequesterSelect(data.session_users || []);
  renderCurrentRatingButton(currentItem);
  renderSessionUsers(data.session_users || []);
  renderPlaybackRepairControls(currentItem);
  renderHostWorkspaceSelection();
  renderGatchaWorkspace();

  const playbackMode = frontendPlaybackMode(data.playback_mode);
  renderAudioVariantBar(currentItem, playbackMode);
  renderAvSyncControls(playbackMode, data.player_settings);
  renderVolumeControls(playbackMode);
  renderKeyShiftControls(playbackMode);
  renderMediaEngineSettings();
  applyStoredVolumeToMountedPlayer();
  renderPlayer(currentItem, playbackMode);
  renderCurrentPresentationScene();
  renderPlayerFullscreenButton();
  renderPresentationOutputControl();
  applyRemotePlayerControl(data.player_control_command, currentItem, playbackMode);
  publishPresentationPlaybackState().catch(() => {});
  renderQueueCurrent(currentItem);
  if (!state.dragItemId) {
    renderPlaylist(data.playlist, data.current_item, data.cache_policy);
  }
  renderHistory(data.history || []);
  renderBackupBanner(
    data.backup,
    data.previous_session,
    Boolean(currentItem),
    data.playlist.length,
    Boolean(data.session_flags?.auto_restored_backup),
  );
  syncRequestSubviewSelection();
  renderGatchaUidFace();
  renderConfirmPopover();
  flushPendingSongTransitionOverlay();
  state.lastPollRenderSignature = renderSignatureForData(data);
}

function renderRequesterSelect(sessionUsers) {
  const users = Array.isArray(sessionUsers) ? sessionUsers : [];
  const entries = state.data?.session_user_entries || [];
  const signature = JSON.stringify([users, entries]);
  if (signature === state.requesterSelectRenderSignature) {
    return;
  }
  state.requesterSelectRenderSignature = signature;

  const previousId = elements.requesterSelect.selectedOptions?.[0]?.dataset.userId;
  const previousValue = entries.find(user => user.id === previousId)?.name || selectedRequesterName();
  elements.requesterSelect.innerHTML = "";

  const placeholder = document.createElement("option");
  placeholder.value = "";
  placeholder.textContent = users.length ? t("session.selectRequester") : t("session.addUserFirst");
  elements.requesterSelect.appendChild(placeholder);

  users.forEach((userName) => {
    const option = document.createElement("option");
    option.value = userName;
    option.dataset.userId = entries.find(user => user.name === userName)?.id || "";
    option.textContent = userName;
    elements.requesterSelect.appendChild(option);
  });

  if (previousValue && users.includes(previousValue)) {
    elements.requesterSelect.value = previousValue;
  } else if (users.length) {
    elements.requesterSelect.value = users[0];
  } else {
    elements.requesterSelect.value = "";
  }
  elements.requesterSelect.disabled = users.length === 0;
  const empty = users.length === 0;
  elements.requesterSelect.hidden = empty;
  elements.requesterSelect.inert = empty;
  elements.requesterSelect.setAttribute("aria-hidden", String(empty));
  if (elements.requesterEmptyButton) {
    elements.requesterEmptyButton.hidden = !empty;
    elements.requesterEmptyButton.inert = !empty;
    elements.requesterEmptyButton.setAttribute("aria-hidden", String(!empty));
  }
  if (elements.requestSessionUserNotice) {
    elements.requestSessionUserNotice.hidden = !empty;
    elements.requestSessionUserNotice.setAttribute("aria-hidden", String(!empty));
    syncRequestSessionUserNoticePlacement();
  }
}

function syncSessionUserControls() {
  state.sessionUserEditor?.sync();
}

function renderSessionUsers() {
  if (!state.sessionUserEditor) {
    state.sessionUserEditor = new window.BilikaraSessionUserEditor({
      stage: document.getElementById("session-user-stage"),
      list: elements.sessionUserList,
      t, post: async (url, payload) => {
        await apiPostStateSnapshot(url, payload);
        render();
      }, message: setAppMessage,
      bindHelp: info => bindHostContextualInfo(info, { actionHelp: false }),
    });
    elements.sessionUserTrash = state.sessionUserEditor.trash;
  }
  state.sessionUserEditor.render(state.data);
}

function syncHostAccountPresentation() {
  const login = state.data?.bbdown?.login;
  const compact = Boolean(window.BilikaraHostLayout?.isPortrait());
  const idle = !login?.state || login.state === "idle";
  // One account component owns its QR visibility in either placement. Visiting
  // Android compact account page must not start login; active QR/polling stays shared.
  elements.bbdownLoginPanel.classList.toggle("hidden", Boolean(login?.logged_in) || (compact && idle));
  document.getElementById("host-account-settings")?.classList.toggle("is-logged", Boolean(login?.logged_in));
}

function setRemoteQrPinned(pinned, { dismissTransient = false } = {}) {
  const nextPinned = Boolean(pinned);
  const wasPinned = state.remoteQrPinned;
  const popup = elements.remoteMiniPopover;
  const control = elements.remoteMiniControl;
  if (wasPinned !== nextPinned) {
    control?.classList.add("is-menu-switching");
    if (popup) {
      popup.__bilikaraPreviewSequence = (popup.__bilikaraPreviewSequence || 0) + 1;
      if (typeof popup.hidePopover === "function" && popup.matches(":popover-open")) popup.hidePopover();
      popup.removeAttribute("popover");
      popup.getAnimations?.().forEach(animation => animation.cancel());
    }
  }
  if (nextPinned) {
    state.cacheSettingsOpen = false;
    state.presentationSettingsOpen = false;
    syncCachePanelVisibility();
    syncPresentationPanelVisibility();
  }
  const changed = state.remoteQrPinned !== nextPinned;
  state.remoteQrPinned = nextPinned;
  elements.remoteMiniControl?.classList.toggle("is-qr-pinned", state.remoteQrPinned);
  elements.remoteMiniPopover?.querySelector(".remote-access-card")
    ?.classList.toggle("is-management-layout", state.remoteQrPinned);
  elements.remoteMiniControl?.classList.toggle(
    "is-qr-dismissed",
    !state.remoteQrPinned && Boolean(dismissTransient || wasPinned),
  );
  elements.remoteMiniTrigger?.setAttribute("aria-expanded", String(state.remoteQrPinned));
  syncRemoteQrPreviewLayer();
  if (changed) {
    document.dispatchEvent(new CustomEvent("bilikara:remote-access-menu", {
      detail: { expanded: state.remoteQrPinned },
    }));
    if ((window.BilikaraNativePresentation || window.BilikaraAndroidPresentation)) publishPresentationOutputState();
    // Flush the replacement layout while transitions are disabled. Future
    // hover entries can animate, but this menu close must stay instantaneous.
    if (popup) void popup.offsetWidth;
    control?.classList.remove("is-menu-switching");
  }
  if (typeof scheduleTopControlPopoverPositionSync === "function") {
    scheduleTopControlPopoverPositionSync();
  }
  if (!state.remoteQrPinned && dismissTransient) {
    const activeElement = document.activeElement;
    if (activeElement && elements.remoteMiniControl?.contains(activeElement)) {
      activeElement.blur();
    }
  }
}

function syncRemoteQrPreviewLayer() {
  const popup = elements.remoteMiniPopover;
  const control = elements.remoteMiniControl;
  if (!popup || !control || typeof popup.showPopover !== "function") return;
  // A phone tap opens the full menu. A focus-triggered desktop preview can
  // otherwise cover its trigger between pointerdown and pointerup.
  const preview = window.matchMedia("(hover: hover) and (pointer: fine)").matches
    && !window.BilikaraHostLayout?.isPortrait()
    && !state.remoteQrPinned && !control.classList.contains("is-qr-dismissed")
    && control.matches(":hover, :focus-within");
  const sequence = popup.__bilikaraPreviewSequence = (popup.__bilikaraPreviewSequence || 0) + 1;
  if (preview) {
    popup.setAttribute("popover", "manual");
    if (!popup.matches(":popover-open")) popup.showPopover();
  } else {
    const finish = () => {
      if (popup.__bilikaraPreviewSequence !== sequence) return;
      if (popup.matches(":popover-open")) popup.hidePopover();
      popup.removeAttribute("popover");
      scheduleTopControlPopoverPositionSync();
    };
    // Pinning changes the same card into a management menu immediately; a
    // hover dismissal keeps its top-layer position until the fade completes.
    if (state.remoteQrPinned) finish();
    else Promise.allSettled((popup.getAnimations?.() || []).map(animation => animation.finished)).then(finish);
  }
  scheduleTopControlPopoverPositionSync();
}

const cacheAdvancedInfoHoverDelayMs = 160;
const cacheAdvancedInfoLeaveDelayMs = 90;
let cacheAdvancedInfoHoverTimer = null;
let cacheAdvancedInfoLeaveTimer = null;

function positionContextualTooltip(info) {
  const button = info?.querySelector?.(".cache-advanced-info-button, [data-contextual-info-anchor]");
  const tooltip = info?.querySelector?.(".cache-advanced-tooltip");
  if (!button || !tooltip || !info.classList.contains("is-visible")) {
    return false;
  }
  const viewportInset = 8;
  const tooltipGap = 7;
  const boundaryRect = tooltip.hasAttribute("popover") ? null
    : info.closest(".confirm-popover, .host-workspace-region")?.getBoundingClientRect();
  const boundaryLeft = Math.max(viewportInset, boundaryRect?.left ?? viewportInset);
  const boundaryRight = Math.min(
    window.innerWidth - viewportInset,
    boundaryRect?.right ?? (window.innerWidth - viewportInset),
  );
  const boundaryTop = Math.max(viewportInset, boundaryRect?.top ?? viewportInset);
  const boundaryBottom = Math.min(
    window.innerHeight - viewportInset,
    boundaryRect?.bottom ?? (window.innerHeight - viewportInset),
  );
  const buttonRect = button.getBoundingClientRect();
  tooltip.style.width = "max-content";
  tooltip.style.maxWidth = `${Math.round(Math.min(320, Math.max(0, boundaryRight - boundaryLeft)))}px`;
  const width = tooltip.offsetWidth;
  tooltip.style.left = "0px";
  tooltip.style.top = "0px";
  tooltip.style.bottom = "auto";
  const height = tooltip.offsetHeight;
  const buttonCenter = buttonRect.left + (buttonRect.width / 2);
  const preferredLeft = buttonCenter - (width / 2);
  const left = Math.max(
    boundaryLeft,
    Math.min(preferredLeft, boundaryRight - width),
  );
  const spaceAbove = buttonRect.top - boundaryTop - tooltipGap;
  const spaceBelow = boundaryBottom - buttonRect.bottom - tooltipGap;
  const direction = spaceAbove >= height || spaceAbove >= spaceBelow ? "up" : "down";
  const top = direction === "up"
    ? buttonRect.top - tooltipGap - height
    : Math.min(
      boundaryBottom - height,
      buttonRect.bottom + tooltipGap,
    );
  const arrowCenter = Math.max(10, Math.min(width - 10, buttonCenter - left));
  const clampedTop = Math.max(boundaryTop, top);
  tooltip.dataset.tooltipDirection = direction;
  tooltip.style.left = `${Math.round(left)}px`;
  tooltip.style.top = `${Math.round(clampedTop)}px`;
  // Top-layer coordinates are viewport coordinates. The bubble's 3px entry
  // translation belongs to motion, not to its settled anchor position.
  if (!tooltip.hasAttribute("popover")) {
    const positionedRect = tooltip.getBoundingClientRect();
    const transform = new DOMMatrixReadOnly(getComputedStyle(tooltip).transform);
    const leftCorrection = left - (positionedRect.left - transform.m41);
    const topCorrection = clampedTop - (positionedRect.top - transform.m42);
    if (Math.abs(leftCorrection) > 0.5) {
      tooltip.style.left = `${Math.round(left + leftCorrection)}px`;
    }
    if (Math.abs(topCorrection) > 0.5) {
      tooltip.style.top = `${Math.round(clampedTop + topCorrection)}px`;
    }
  }
  tooltip.style.setProperty("--contextual-tooltip-arrow-left", `${arrowCenter - 6}px`);
  return true;
}

function syncVisiblePlaybackContextualTooltipPosition() {
  state.playbackTooltipPositionFrame = null;
  document.querySelectorAll(
    ".cache-advanced-info.is-visible",
  ).forEach(positionContextualTooltip);
}

function schedulePlaybackContextualTooltipPositionSync() {
  if (state.playbackTooltipPositionFrame !== null) {
    return;
  }
  state.playbackTooltipPositionFrame = window.requestAnimationFrame(
    syncVisiblePlaybackContextualTooltipPosition,
  );
}

function compactTopControlPopoverEntries() {
  return [
    [elements.remoteMiniTrigger, elements.remoteMiniPopover],
    [elements.presentationSettingsToggle, elements.presentationSettingsPanel],
    [elements.cacheSettingsToggle, elements.cachePanel],
  ];
}

function syncTopControlPopoverPositions() {
  state.topControlPopoverPositionFrame = null;
  const viewportInset = 12;
  const popupGap = 8;
  compactTopControlPopoverEntries().forEach(([trigger, popup]) => {
    if (!trigger || !popup) {
      return;
    }
    if (popup === elements.cachePanel && globalThis.BilikaraHostLayout?.isPortrait()) return;
    if (popup === elements.presentationSettingsPanel && popup.closest(".android-display-settings")) return;
    if (popup === elements.cachePanel && popup.offsetWidth > 0) {
      const style = window.getComputedStyle(popup);
      const borders = (parseFloat(style.borderLeftWidth) || 0)
        + (parseFloat(style.borderRightWidth) || 0);
      const scrollbarWidth = Math.max(0, popup.offsetWidth - popup.clientWidth - borders);
      popup.style.setProperty("--cache-panel-scrollbar-width", `${scrollbarWidth}px`);
    }
    // Border-box layout size stays stable throughout the entrance/exit scale.
    // Hover previews and management menus use the same viewport anchor.
    popup.style.position = "fixed";
    const triggerRect = trigger.getBoundingClientRect();
    const popupWidth = popup.offsetWidth;
    if (!popupWidth) return;
    const preferredLeft = triggerRect.right - popupWidth;
    const left = Math.max(
      viewportInset,
      Math.min(preferredLeft, window.innerWidth - viewportInset - popupWidth),
    );
    popup.style.left = `${Math.round(left)}px`;
    popup.style.right = "auto";
    popup.style.top = `${Math.round(triggerRect.bottom + popupGap)}px`;
  });
}

function scheduleTopControlPopoverPositionSync() {
  if (state.topControlPopoverPositionFrame !== null) {
    return;
  }
  state.topControlPopoverPositionFrame = window.requestAnimationFrame(
    syncTopControlPopoverPositions,
  );
}

document.addEventListener("bilikara:top-control-popover", scheduleTopControlPopoverPositionSync);

function resetContextualTooltipPosition(info) {
  const tooltip = info?.querySelector?.(".cache-advanced-tooltip");
  if (!tooltip) {
    return;
  }
  // Keep the top-layer bubble and its anchor until the exit transition ends.
  // A quick reopen owns the same node and must not be hidden by a stale close.
  const animations = tooltip.getAnimations?.() || [];
  const closing = tooltip.__bilikaraCloseSequence = (tooltip.__bilikaraCloseSequence || 0) + 1;
  Promise.allSettled(animations.map(animation => animation.finished)).then(() => {
    if (info.classList.contains("is-visible") || tooltip.__bilikaraCloseSequence !== closing) return;
    if (typeof tooltip.hidePopover === "function" && tooltip.matches(":popover-open")) tooltip.hidePopover();
    for (const property of ["left", "right", "top", "bottom", "width", "max-width", "--contextual-tooltip-arrow-left"]) {
      tooltip.style.removeProperty(property);
    }
    delete tooltip.dataset.tooltipDirection;
  });
}

function setCacheAdvancedInfoVisible(info, { pinned = false } = {}) {
  if (!info) {
    return false;
  }
  document.querySelectorAll(".cache-advanced-info.is-visible").forEach((candidate) => {
    if (candidate === info) {
      return;
    }
    candidate.classList.remove("is-visible", "is-pinned");
    candidate.querySelector(".cache-advanced-info-button")?.setAttribute("aria-expanded", "false");
    resetContextualTooltipPosition(candidate);
  });
  const tooltip = info.querySelector(".cache-advanced-tooltip");
  if (tooltip) tooltip.__bilikaraCloseSequence = (tooltip.__bilikaraCloseSequence || 0) + 1;
  if (typeof tooltip?.showPopover === "function") {
    tooltip.setAttribute("popover", "manual");
    if (!tooltip.matches(":popover-open")) tooltip.showPopover();
  }
  // Establish the hidden style after showPopover's display change so the
  // existing opacity/transform transition also runs inside export dialogs.
  if (tooltip) getComputedStyle(tooltip).opacity;
  info.classList.add("is-visible");
  info.classList.toggle("is-pinned", pinned);
  info.querySelector(".cache-advanced-info-button")?.setAttribute("aria-expanded", "true");
  positionContextualTooltip(info);
  return true;
}

function closeCacheAdvancedInfo({ includePinned = true } = {}) {
  if (cacheAdvancedInfoHoverTimer) {
    window.clearTimeout(cacheAdvancedInfoHoverTimer);
    cacheAdvancedInfoHoverTimer = null;
  }
  if (cacheAdvancedInfoLeaveTimer) {
    window.clearTimeout(cacheAdvancedInfoLeaveTimer);
    cacheAdvancedInfoLeaveTimer = null;
  }
  let closed = false;
  document.querySelectorAll(".cache-advanced-info.is-visible").forEach((info) => {
    if (!includePinned && info.classList.contains("is-pinned")) {
      return;
    }
    closed = true;
    info.classList.remove("is-visible", "is-pinned");
    info.querySelector(".cache-advanced-info-button")?.setAttribute("aria-expanded", "false");
    resetContextualTooltipPosition(info);
  });
  return closed;
}

function showCacheAdvancedInfoTransient(info, source) {
  if (info?.classList.contains("is-pinned")) {
    return true;
  }
  const pinned = document.querySelector(".cache-advanced-info.is-pinned");
  if (source === "pointer" && pinned && pinned !== info) {
    return false;
  }
  return setCacheAdvancedInfoVisible(info);
}

function cacheAdvancedInfoSupportsHover(event) {
  if (event.pointerType === "touch") {
    return false;
  }
  return window.matchMedia?.("(any-hover: hover) and (any-pointer: fine)").matches !== false;
}


function renderProvidedRemoteQr(source, { image, placeholder }, emptyMessage = "") {
  if (!image || !placeholder) {
    return;
  }
  const normalizedSource = String(source || "").trim();
  if (image.__bilikaraQrImage === normalizedSource) {
    return;
  }
  image.__bilikaraQrImage = normalizedSource;
  image.classList.add("hidden");
  if (!normalizedSource) {
    image.removeAttribute("src");
    placeholder.textContent = emptyMessage || t("remote.noAddress");
    placeholder.classList.remove("hidden");
    return;
  }
  placeholder.textContent = t("remote.qrLoading");
  placeholder.classList.remove("hidden");
  image.onload = () => {
    if (image.__bilikaraQrImage !== normalizedSource) return;
    placeholder.classList.add("hidden");
    image.classList.remove("hidden");
  };
  image.onerror = () => {
    if (image.__bilikaraQrImage !== normalizedSource) return;
    image.classList.add("hidden");
    placeholder.textContent = t("remote.qrImageFailed");
    placeholder.classList.remove("hidden");
  };
  image.src = normalizedSource;
}

function renderPlayerFullscreenRemoteAccess({
  localQrUrl,
  localDisplayUrl,
  localHint,
  internetActive,
  internetQrImage,
  internetPassword,
  internetConnectedCount,
}) {
  const normalizedLocalQrUrl = String(localQrUrl || "").trim();
  const normalizedLocalDisplayUrl = String(localDisplayUrl || "").trim();
  elements.playerFullscreenRemotePopover?.querySelector(".remote-access-card")
    ?.classList.toggle("is-local-only-preview", !internetActive);
  setTextContent(elements.playerFullscreenRemoteUrl,
    normalizedLocalDisplayUrl ? (new URL(normalizedLocalDisplayUrl).origin + new URL(normalizedLocalDisplayUrl).pathname) : "");
  elements.playerFullscreenRemoteUrl?.classList.remove("hidden");
  elements.playerFullscreenRemoteUrl?.setAttribute("aria-disabled", String(!normalizedLocalDisplayUrl));
  if (elements.playerFullscreenRemoteUrl) {
    if (normalizedLocalDisplayUrl) elements.playerFullscreenRemoteUrl.href = normalizedLocalDisplayUrl;
    else elements.playerFullscreenRemoteUrl.removeAttribute("href");
    elements.playerFullscreenRemoteUrl.tabIndex = normalizedLocalDisplayUrl ? 0 : -1;
  }
  if (!normalizedLocalDisplayUrl) setTextContent(elements.playerFullscreenRemoteUrl, t("remote.noAddress"));
  setTextContent(elements.playerFullscreenRemoteUrlHint, String(localHint || "").trim());
  setTextContent(
    elements.playerFullscreenPublicMeta,
    internetActive
      ? t("internetRemote.createdStatus", { count: internetConnectedCount })
      : t("internetRemote.notCreated"),
  );
  elements.playerFullscreenPublicMeta?.classList.toggle("is-active", internetActive);
  setTextContent(
    elements.playerFullscreenPublicConnectionCount,
    String(internetActive ? internetConnectedCount : 0),
  );
  elements.playerFullscreenPublicRoom?.classList.toggle("hidden", !internetActive);
  setTextContent(
    elements.playerFullscreenPublicPassword,
    internetActive ? String(internetPassword || "").trim() : "",
  );

  renderRemoteQr(normalizedLocalQrUrl, [{
    image: elements.playerFullscreenRemoteQrImage,
    placeholder: elements.playerFullscreenRemoteQrPlaceholder,
    size: 220,
    emptyMessage: localHint || t("internetRemote.notReady"),
  }]);
  renderProvidedRemoteQr(
    internetActive ? internetQrImage : "",
    {
      image: elements.playerFullscreenPublicQrImage,
      placeholder: elements.playerFullscreenPublicQrPlaceholder,
    },
    internetActive ? t("remote.qrLoading") : t("internetRemote.notCreated"),
  );
}

function normalizedRemoteHttpUrl(value) {
  const candidate = String(value || "").trim();
  // An absent snapshot/address is not a link to the current Host page.
  if (!candidate) return "";
  try {
    const parsed = new URL(candidate, window.location.href);
    return ["http:", "https:"].includes(parsed.protocol) ? parsed.href : "";
  } catch {
    return "";
  }
}

function remoteUrlUsesLoopback(value) {
  const normalizedUrl = normalizedRemoteHttpUrl(value);
  if (!normalizedUrl) return false;
  const hostname = new URL(normalizedUrl).hostname
    .replace(/^\[|\]$/gu, "")
    .replace(/\.$/u, "")
    .toLowerCase();
  return hostname === "localhost"
    || hostname.endsWith(".localhost")
    || hostname === "::1"
    || hostname === "0:0:0:0:0:0:0:1"
    || hostname.startsWith("127.")
    || hostname.startsWith("::ffff:127.");
}

function updateRemoteAccessFailure(failure, sequence) {
  if (sequence < state.remoteAccessOutcomeSequence) return;
  state.remoteAccessOutcomeSequence = sequence;
  if (JSON.stringify(failure) === JSON.stringify(state.remoteAccessFailure)) return;
  state.remoteAccessFailure = failure;
  renderRemoteAccess(state.data?.remote_access);
  publishPresentationOutputState();
}

function localRemoteAccessView(remoteAccess) {
  const failure = state.remoteAccessFailure;
  if (failure) {
    const key = failure.kind === "http" && [401, 403].includes(failure.status)
      ? "remote.accessDenied" : `remote.access${failure.kind[0].toUpperCase()}${failure.kind.slice(1)}`;
    return { url: "", hint: t(key, { status: failure.status }) };
  }
  if (!remoteAccess) return { url: "", hint: t(state.hasValidStateResponse ? "remote.accessInvalid" : "remote.accessWaiting") };
  const candidates = [remoteAccess.preferred_url, ...(Array.isArray(remoteAccess.lan_urls) ? remoteAccess.lan_urls : []), remoteAccess.local_url];
  const urls = candidates.map(normalizedRemoteHttpUrl).filter(value => {
    if (!value) return false;
    const url = new URL(value);
    return !url.username && !url.password && ["/remote", "/remote/", "/remote.html"].includes(url.pathname);
  });
  const url = urls.find(value => !remoteUrlUsesLoopback(value)) || "";
  if (!url) return { url: "", hint: t(urls.length ? "remote.noLanHint" : "remote.accessInvalid") };
  const source = String(remoteAccess.qr_image || "");
  const qrKey = JSON.stringify([url, source]);
  if (state.remoteAccessQrFailure === qrKey || (document.documentElement.dataset.nativeHost === "true" && !source.startsWith("data:image/svg+xml;base64,"))) {
    return { url: "", hint: t("remote.qrFailed") };
  }
  return { url, hint: t("internetRemote.localSameNetwork") };
}

function remoteAccessForPresentation() {
  const access = state.data?.remote_access;
  const view = localRemoteAccessView(access);
  return { ...access, preferred_url: view.url, local_url: view.url,
    qr_image: view.url ? access?.qr_image || "" : "", unavailable_message: view.url ? "" : view.hint };
}

function renderRemoteAccess(remoteAccess) {
  const view = localRemoteAccessView(remoteAccess);
  const displayUrl = view.url;
  const shareableUrl = view.url;
  const popoverTargetUrl = view.url;
  const displayHint = view.hint;
  const internetDisplay = state.internetRemoteDisplay;
  const localConnectedCount = Math.max(0, Math.trunc(Number(remoteAccess?.connected_count) || 0));
  const internetActive = Boolean(
    internetDisplay?.mode === "internet"
      && internetDisplay?.active
      && internetDisplay?.url,
  );
  const internetQrImage = internetActive ? String(internetDisplay?.qr_image || "") : "";
  const internetPassword = internetActive ? String(internetDisplay?.password || "") : "";
  const internetConnectedCount = internetActive
    ? Math.max(0, Math.trunc(Number(internetDisplay?.connected_count) || 0))
    : 0;
  const signature = JSON.stringify({
    language: state.language,
    displayUrl,
    displayHint,
    shareableUrl,
    internetActive,
    internetQrImage,
    internetPassword,
    internetConnectedCount,
    localConnectedCount,
    // Native QR is provided independently of the URL; missing -> ready must
    // redraw even when the LAN address has not changed.
    nativeQrImage: document.documentElement?.dataset?.nativeHost === "true"
      ? String(remoteAccess?.qr_image || "") : "",
  });
  if (signature === state.remoteAccessRenderSignature) {
    return;
  }
  state.remoteAccessRenderSignature = signature;
  document.querySelectorAll("[data-local-connection-count]").forEach(node => {
    setTextContent(node, String(localConnectedCount));
  });
  document.querySelectorAll("[data-local-connection-label]").forEach(node => {
    setTextContent(node, t("remote.connectionCount", { count: localConnectedCount }));
  });

  for (const link of [elements.remoteUrlLink, elements.remotePopoverUrlLink]) {
    if (!link) continue;
    link.classList.remove("hidden");
    if (displayUrl) link.setAttribute("href", displayUrl);
    else link.removeAttribute("href");
    link.setAttribute("aria-disabled", String(!displayUrl));
    link.tabIndex = displayUrl ? 0 : -1;
    link.dataset.shareable = String(Boolean(displayUrl));
    link.textContent = displayUrl ? new URL(displayUrl).origin + new URL(displayUrl).pathname : t("remote.noAddress");
    link.title = displayUrl || displayHint;
  }
  setTextContent(elements.remoteUrlHint, displayHint);
  setTextContent(elements.remotePopoverUrlHint, displayHint);
  for (const button of [elements.copyRemoteUrlButton, elements.remotePopoverCopyLink]) {
    button?.classList.remove("hidden");
    if (button) button.disabled = !shareableUrl || button.getAttribute("aria-busy") === "true";
  }

  renderRemoteQr(displayUrl, [
    { image: elements.remoteQrImage, placeholder: elements.remoteQrPlaceholder, size: 220, emptyMessage: displayHint },
  ]);
  renderRemoteQr(shareableUrl, [
    {
      image: elements.remotePopoverQrImage,
      placeholder: elements.remotePopoverQrPlaceholder,
      size: 220,
      emptyMessage: displayHint,
    },
    {
      image: elements.remoteMiniQrImage,
      placeholder: elements.remoteMiniQrPlaceholder,
      size: 132,
      emptyMessage: displayHint,
    },
  ]);
  renderPlayerFullscreenRemoteAccess({
    localQrUrl: shareableUrl,
    localDisplayUrl: popoverTargetUrl,
    localHint: displayHint,
    internetActive,
    internetQrImage,
    internetPassword,
    internetConnectedCount,
  });
}

function renderRemoteQr(url, targets = []) {
  const normalizedUrl = String(url || "").trim();
  if (!normalizedUrl) {
    targets.forEach(({ image, placeholder, emptyMessage = t("remote.noAddress") }) => {
      if (image) {
        image.onload = null;
        image.onerror = null;
        image.dataset.qrState = "no-address";
        image.classList.add("hidden");
        image.removeAttribute("src");
        delete image.dataset.qrUrl;
      }
      if (placeholder) {
        placeholder.textContent = emptyMessage;
        placeholder.classList.remove("hidden");
      }
    });
    return;
  }

  targets.forEach(({ image, placeholder, size = 220 }) => {
    if (!image || !placeholder) {
      return;
    }

    const nativeHost = document.documentElement?.dataset?.nativeHost === "true";
    const qrUrl = nativeHost
      ? String(state.data?.remote_access?.qr_image || "")
      : `https://api.qrserver.com/v1/create-qr-code/?size=${size}x${size}&margin=0&data=${encodeURIComponent(normalizedUrl)}`;
    if (nativeHost && !qrUrl.startsWith("data:image/svg+xml;base64,")) {
      image.onload = null;
      image.onerror = null;
      delete image.dataset.qrUrl;
      image.dataset.qrState = qrUrl ? "invalid-source" : "missing-source";
      image.removeAttribute("src");
      image.classList.add("hidden");
      placeholder.textContent = t("remote.qrFailed");
      placeholder.classList.remove("hidden");
      return;
    }
    if (image.dataset.qrUrl === qrUrl) {
      return;
    }

    image.dataset.qrUrl = qrUrl;
    image.dataset.qrState = "loading";
    image.classList.add("hidden");
    placeholder.textContent = t("remote.qrLoading");
    placeholder.classList.remove("hidden");
    image.onload = () => {
      if (image.dataset.qrUrl !== qrUrl) return;
      image.dataset.qrState = "loaded";
      placeholder.classList.add("hidden");
      image.classList.remove("hidden");
    };
    image.onerror = () => {
      if (image.dataset.qrUrl !== qrUrl) return;
      image.dataset.qrState = "failed";
      image.dataset.qrFailures = String((Number(image.dataset.qrFailures) || 0) + 1);
      image.classList.add("hidden");
      placeholder.textContent = t("remote.qrFailed");
      placeholder.classList.remove("hidden");
      state.remoteAccessQrFailure = JSON.stringify([normalizedUrl, String(state.data?.remote_access?.qr_image || "")]);
      renderRemoteAccess(state.data?.remote_access);
      publishPresentationOutputState();
    };
    image.src = qrUrl;
  });
}

document.addEventListener("bilikara:internet-remote-display", (event) => {
  const detail = event.detail && typeof event.detail === "object" ? event.detail : {};
  state.internetRemoteDisplay = {
    mode: detail.mode === "internet" ? "internet" : "local",
    active: Boolean(detail.active),
    url: String(detail.url || "").slice(0, 4096),
    qr_image: String(detail.qr_image || "").slice(0, 1_000_000),
    password: String(detail.password || "").slice(0, 32),
    connected_count: Math.max(0, Math.trunc(Number(detail.connected_count) || 0)),
    hint: String(detail.hint || "").slice(0, 512),
  };
  state.remoteAccessRenderSignature = "";
  renderRemoteAccess(state.data?.remote_access || null);
  publishPresentationOutputState();
});

async function copyRemoteUrlFromLink(link) {
  const url = normalizedRemoteHttpUrl(link?.getAttribute("href") || "");
  if (!url) {
    setAppMessage(t("remote.copyUnavailable"), true);
    return;
  }

  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(url);
    } else {
      const input = document.createElement("input");
      input.value = url;
      document.body.appendChild(input);
      input.select();
      document.execCommand("copy");
      input.remove();
    }
    setAppMessage(t("remote.copySuccess"));
  } catch {
    setAppMessage(t("remote.copyFailed"), true);
  }
}

async function copyRemoteUrl() {
  await copyRemoteUrlFromLink(elements.remoteUrlLink);
}

function renderListHeader(playlist, history) {
  const signature = JSON.stringify({
    queueCount: playlist.length,
    historyCount: history.length,
    language: state.language,
  });

  if (signature === state.listHeaderRenderSignature) {
    return;
  }
  state.listHeaderRenderSignature = signature;

  setTextContent(elements.listTag, t("list.tag"));
  setTextContent(elements.listTitle, t("list.title"));
  setTextContent(elements.queueCount, t("list.count", { count: playlist.length }));
  setTextContent(elements.historyCount, t("history.count", { count: history.length }));
  setClassToggle(elements.clearHistoryButton, "hidden", !history.length);
}

function renderCacheSettings(bbdown, ffmpeg, cachePolicy) {
  const login = bbdown?.login || { logged_in: Boolean(bbdown?.logged_in) };
  // Legacy Host transports can still report an actual media-tool failure.
  // Native libav is checked before Host startup; it has no separate UI lamp.
  const mediaStatus = ffmpeg?.state === "disabled" ? { state: "ready" } : ffmpeg;
  const native = (cachePolicy?.download_source || bbdown?.download_source) === "native";
  const nativeReady = bbdown?.native_runtime_ready ?? bbdown?.ready;
  const downloadState = native
    ? (nativeReady === true ? "ready" : nativeReady === false ? "failed" : "idle")
    : bbdown?.state;
  const serviceState = aggregateToolStatusState(
    { state: downloadState }, mediaStatus,
    // Login is optional for ordinary playback. QR expiry is never a runtime failure.
    { state: login.logged_in ? "ready" : "warning" },
  );
  const currentQuality = String(cachePolicy?.video_quality || "1080P 高码率");
  const playbackModeText = formatQualityLabel(currentQuality);
  const cacheChipMeta = formatCacheChipMeta(cachePolicy);
  const cacheUsageDetail = formatCacheUsage(cachePolicy);
  const bbdownTitle = `Bilibili ${localizedBBDownLoginMessage(login.message) || t(login.logged_in ? "service.loggedIn" : "service.notLoggedIn")}`;
  const signature = JSON.stringify({
    serviceState,
    playbackModeText,
    downloadState,
    bbdownTitle,
    login: bbdown?.login || { logged_in: Boolean(bbdown?.logged_in) },
    sessionChoicePending: Boolean(state.data?.session_flags?.startup_choice_pending),
    language: state.language,
  });

  if (signature !== state.cacheSettingsRenderSignature) {
    state.cacheSettingsRenderSignature = signature;

    syncToolIndicator(elements.serviceStatusIndicator, serviceState);
    setTextContent(elements.playbackModeSummary, playbackModeText);
    setTextContent(elements.playbackModeCurrent, playbackModeText);
    renderBBDownLogin(bbdown?.login || { logged_in: Boolean(bbdown?.logged_in) });
    if (elements.bbdownStatusRow && elements.bbdownStatusRow.title !== bbdownTitle) {
      elements.bbdownStatusRow.title = bbdownTitle;
    }
  }

  setTextContent(elements.cacheChipMeta, cacheChipMeta);
  renderCacheUsageDetail(cacheUsageDetail);
  renderCacheSlider(cachePolicy);
  renderAdvanceDelaySlider(state.data?.player_settings);
  renderCachePolicyControls(cachePolicy);
  renderUpdatePreviewControl();
  if (elements.cachePanelVersion) {
    const { version, source_commit_short: commit } = state.data?.app || {};
    const versionText = [version ? `bilikara ${version}` : "bilikara", commit].filter(Boolean).join(" · ");
    if (elements.cachePanelVersion.textContent !== versionText) {
      elements.cachePanelVersion.textContent = versionText;
    }
  }
  syncCachePanelVisibility();
}

function appUpdateStatus() {
  return state.data?.app_update || {};
}

function isAppUpdateBusy(update = appUpdateStatus()) {
  return Boolean(state.updateInstallRequestInFlight) || ["checking", "downloading", "installing", "prepared", "restarting"].includes(String(update?.state || ""));
}

function appUpdateMatchesSelectedChannel(update = appUpdateStatus()) {
  return typeof update?.include_preview === "boolean"
    && update.include_preview === state.updatePreviewEnabled;
}

function isEligibleCurrentChannelUpdate(update = appUpdateStatus()) {
  if (
    !appUpdateMatchesSelectedChannel(update)
    || String(update?.state || "") !== "available"
    || update?.error
    || update?.requires_recheck
  ) {
    return false;
  }
  const eligibleActions = new Set([
    "normal_upgrade",
    "preview_to_stable",
    "development_to_stable",
    "development_to_preview",
  ]);
  if (!eligibleActions.has(String(update?.update_action || ""))) {
    return false;
  }
  return Boolean(
    update?.eligible_update
    ?? (update?.update_available || update?.switch_to_release_available),
  );
}

function selectedUpdateChannel() {
  return state.updatePreviewEnabled ? "preview" : "stable";
}

function shouldPresentCurrentChannelUpdate(update = appUpdateStatus()) {
  if (!isEligibleCurrentChannelUpdate(update)) {
    return false;
  }
  return state.updateAutomaticEnabled
    || state.updateManualVisibleChannel === selectedUpdateChannel();
}

function appUpdateProgressPercent(update = appUpdateStatus()) {
  const totalBytes = Number(update?.total_bytes || 0);
  const downloadedBytes = Number(update?.downloaded_bytes || 0);
  let percent = Number(update?.progress || 0) * 100;
  if (totalBytes > 0 && downloadedBytes >= 0) {
    percent = (downloadedBytes / totalBytes) * 100;
  }
  if (!Number.isFinite(percent)) {
    return 0;
  }
  return Math.max(0, Math.min(100, Math.round(percent)));
}

function appUpdateButtonText(update = appUpdateStatus()) {
  const stateValue = String(update?.state || "");
  if (state.updateCheckRequestInFlight || stateValue === "checking") {
    return t("status.checking");
  }
  if (stateValue === "downloading") {
    const percent = appUpdateProgressPercent(update);
    return percent > 0
      ? t("service.updateDownloadingPercent", { percent })
      : t("service.updateDownloading");
  }
  if (stateValue === "installing" || stateValue === "prepared") {
    return t("service.updateInstalling");
  }
  if (stateValue === "restarting") {
    return t("service.updateRestarting");
  }
  if (shouldPresentCurrentChannelUpdate(update)) {
    const version = String(update?.latest_version || "").trim();
    return update?.auto_update_supported
      ? t("service.update")
      : t("service.viewVersion", { version });
  }
  return t("service.checkUpdate");
}

function updateIndicatorAccessibleText(update = appUpdateStatus()) {
  const version = String(update?.latest_version || "").trim();
  const action = update?.auto_update_supported
    ? t("service.update")
    : t("service.viewVersion", { version });
  return t("service.updateAvailableAction", { version, action });
}

function syncUpdateIndicator(element, visible, accessibleText) {
  if (!element) {
    return;
  }
  setClassToggle(element, "hidden", !visible);
  if (visible) {
    element.setAttribute("aria-label", accessibleText);
  } else {
    element.removeAttribute("aria-label");
  }
}

function maybeReportManualUpdateCheckOutcome(update) {
  const pending = state.manualUpdateCheck;
  if (
    !pending
    || !appUpdateMatchesSelectedChannel(update)
    || Boolean(update?.include_preview) !== pending.includePreview
    || Number(update?.updated_at || 0) <= pending.startedAt
    || String(update?.state || "") === "checking"
  ) {
    return;
  }
  state.manualUpdateCheck = null;
  state.updateManualVisibleChannel = isEligibleCurrentChannelUpdate(update)
    ? selectedUpdateChannel()
    : "";
  if (String(update?.state || "") === "failed") {
    setAppMessage(update?.error || update?.message || t("service.updateFailed"), true);
    return;
  }
  if (update?.requires_recheck) return;
  if (!isEligibleCurrentChannelUpdate(update)) {
    setAppMessage(t("service.upToDate"));
  }
}

// A previous helper's kept outcome arrives once, in the Host's first status.
function maybeReportLastInstall(update) {
  const last = update?.last_install;
  if (!last?.operation || state.reportedLastInstall === last.operation) return;
  state.reportedLastInstall = last.operation;
  const log = String(last.log || "");
  if (last.relaunch_failed === true) {
    const key = last.result === "installed" ? "service.updateLastInstalledRestartFailed" : "service.updateLastFailedRestartFailed";
    setAppMessage(t(key, { log, version: String(update.current_version || "") }), true, key);
  } else if (last.result === "installed") {
    setAppMessage(t("service.updateLastInstalled", { version: String(update.current_version || "") }));
  } else {
    const key = last.result === "owners_running" ? "service.updateLastOwnersRunning" : "service.updateLastFailed";
    setAppMessage(t(key, { log }), true, key);
  }
}

function renderUpdatePreviewControl() {
  const update = appUpdateStatus();
  maybeReportLastInstall(update);
  if (update.state === "prepared") {
    globalThis.BilikaraHostUpdates?.applyPrepared?.(update).catch((error) => setAppMessage(error.message, true));
  }
  const cancelButton = elements.updateCancelButton;
  if (cancelButton) cancelButton.hidden = update.cancellable !== true;
  maybeReportManualUpdateCheckOutcome(update);
  const busy = state.updateCheckRequestInFlight || isAppUpdateBusy(update);
  const eligible = shouldPresentCurrentChannelUpdate(update);
  const accessibleText = eligible ? updateIndicatorAccessibleText(update) : "";
  if (elements.updateAutomaticCheckbox) {
    elements.updateAutomaticCheckbox.checked = state.updateAutomaticEnabled;
    elements.updateAutomaticCheckbox.disabled = state.updatePreferenceSaveInFlight;
  }
  if (elements.updatePreviewCheckbox) {
    elements.updatePreviewCheckbox.checked = state.updatePreviewEnabled;
    elements.updatePreviewCheckbox.disabled = busy || state.updatePreferenceSaveInFlight;
  }
  if (elements.updateCheckButton) {
    elements.updateCheckButton.disabled = busy;
    if (busy) {
      elements.updateCheckButton.setAttribute("aria-busy", "true");
    } else {
      elements.updateCheckButton.removeAttribute("aria-busy");
    }
    setTextContent(elements.updateCheckButton, appUpdateButtonText(update));
    setElementTitle(
      elements.updateCheckButton,
      appUpdateMatchesSelectedChannel(update)
        ? update?.message || update?.error || t("service.checkUpdateTitle")
        : t("service.checkUpdateTitle"),
    );
  }
  syncUpdateIndicator(elements.settingsUpdateIndicator, eligible, accessibleText);
  if (elements.updateVersionBadge) {
    setClassToggle(elements.updateVersionBadge, "hidden", !eligible);
    setTextContent(
      elements.updateVersionBadge,
      eligible
        ? t("service.newVersionBadge", { version: String(update?.latest_version || "") })
        : "",
    );
    if (eligible) {
      elements.updateVersionBadge.setAttribute("aria-label", accessibleText);
    } else {
      elements.updateVersionBadge.removeAttribute("aria-label");
    }
  }
  if (elements.appUpdateStatus) {
    let statusText = "";
    if (eligible) {
      statusText = "";
    } else if (!state.updateAutomaticEnabled && !state.manualUpdateCheck) {
      statusText = "";
    } else if (state.updateCheckRequestInFlight || update.state === "checking"
      || update?.requires_recheck || !appUpdateMatchesSelectedChannel(update)) {
      // The action already communicates checking; channel changes are not errors.
      statusText = "";
    } else {
      statusText = ["android", "ios"].includes(globalThis.document?.documentElement?.dataset?.hostPlatform) && !update?.error
        ? update?.state === "up_to_date" ? t("service.noUpdateAvailable")
          : update?.supported === false ? t("service.featureUnavailable") : String(update?.message || "")
        : String(update?.error || update?.message || "");
    }
    setTextContent(elements.appUpdateStatus, statusText);
  }
}

function renderPlaybackRepairControls(currentItem) {
  const button = elements.currentCacheRetryButton;
  if (!button) {
    return;
  }
  const hasCurrentItem = Boolean(currentItem?.id);
  button.disabled = !hasCurrentItem || button.getAttribute("aria-busy") === "true";
  button.title = hasCurrentItem
    ? t("service.retryCurrentTitle")
    : t("service.noCurrentSong");
}

function renderBBDownLogin(login, { startIfNeeded = true } = {}) {
  const loggedIn = Boolean(login?.logged_in);
  const signature = JSON.stringify([login || {}, state.bbdownLoginRequesting]);
  if (signature !== state.bbdownLoginRenderSignature) {
    state.bbdownLoginRenderSignature = signature;
    if (elements.bbdownLoginButton) {
      setClassToggle(elements.bbdownLoginButton, "is-logged", loggedIn);
      setClassToggle(elements.bbdownLoginButton, "is-unlogged", !loggedIn);
      elements.bbdownLoginButton.classList.remove("is-unknown");
      const label = elements.bbdownLoginButton.querySelector(".bbdown-login-label");
      setTextContent(label, loggedIn ? t("service.loggedIn") : t("service.notLoggedIn"));
      elements.bbdownLoginButton.title = loggedIn ? t("service.bbdownLogoutTitle") : t("service.bbdownLoginTitle");
    }

    setClassToggle(elements.bbdownLoginPanel, "hidden", loggedIn);
    if (elements.bbdownLoginLink) {
      let loginUrl = "";
      const desktopLogin = document.documentElement.dataset.hostPlatform === "desktop"
        && Boolean(window.BilikaraDesktopPlatform?.openBilibiliLogin);
      try {
        const url = new URL(login?.login_url || "");
        if (!state.bbdownLoginRequesting && !loggedIn && login?.state === "waiting" && url.href.length <= 4096 && url.protocol === "https:"
          && ["account.bilibili.com", "passport.bilibili.com"].includes(url.hostname)
          && !url.username && !url.password && (!url.port || url.port === "443")) loginUrl = url.href;
      } catch { /* Older Hosts do not publish a login link. */ }
      if (desktopLogin && !loggedIn && !state.bbdownLoginRequesting) loginUrl = "https://account.bilibili.com/login";
      elements.bbdownLoginLink.hidden = !loginUrl;
      document.getElementById("bbdown-login-alternative").hidden = !loginUrl;
      if (loginUrl) elements.bbdownLoginLink.href = loginUrl;
      else elements.bbdownLoginLink.removeAttribute("href");
    }
    if (!loggedIn) {
      const qrImage = String(login?.qr_image || "");
      const qrText = String(login?.qr_text || "");
      if (elements.bbdownLoginQrImage) {
        setClassToggle(elements.bbdownLoginQrImage, "hidden", !qrImage);
        if (qrImage && elements.bbdownLoginQrImage.src !== qrImage) {
          elements.bbdownLoginQrImage.src = qrImage;
        } else if (!qrImage && elements.bbdownLoginQrImage.hasAttribute("src")) {
          elements.bbdownLoginQrImage.removeAttribute("src");
        }
      }
      if (elements.bbdownLoginQrText) {
        setClassToggle(elements.bbdownLoginQrText, "hidden", Boolean(qrImage) || !qrText);
        setTextContent(elements.bbdownLoginQrText, qrText);
      }
      if (elements.bbdownLoginMessage) {
        setTextContent(elements.bbdownLoginMessage, localizedBBDownLoginMessage(login?.message) || t("service.qrPreparing"));
        setClassToggle(elements.bbdownLoginMessage, "is-error", login?.state === "failed");
      }
    }
  }

  syncHostAccountPresentation();
  syncAndroidLoginLabel();
  if (loggedIn) {
    return;
  }
  if (startIfNeeded) maybeStartBBDownLogin(login);
}

function syncAndroidLoginLabel() {
  if (!["android", "ios"].includes(document.documentElement.dataset.hostPlatform)) return;
  const button = elements.bbdownLoginButton;
  const loggedIn = Boolean(state.data?.bbdown?.login?.logged_in || state.data?.bbdown?.logged_in);
  if (!loggedIn) delete button.dataset.logoutArmed;
  setTextContent(button.querySelector(".bbdown-login-label"), t(loggedIn
    ? button.dataset.logoutArmed === "true" ? "service.logout" : "service.loggedIn"
    : "service.notLoggedIn"));
}

function resetMobileLogoutConfirmation() {
  if (!["android", "ios"].includes(document.documentElement.dataset.hostPlatform)) return;
  if (!elements.bbdownLoginButton?.hasAttribute("data-logout-armed")) return;
  delete elements.bbdownLoginButton.dataset.logoutArmed;
  syncAndroidLoginLabel();
}
for (const eventName of ["pointerdown", "click", "focusin"]) {
  document.addEventListener(eventName, event => {
    if (!elements.bbdownLoginButton?.contains(event.target)) resetMobileLogoutConfirmation();
  }, true);
}
window.addEventListener("bilikara:ios-dock-select", resetMobileLogoutConfirmation);
document.addEventListener("keydown", event => { if (event.key === "Escape") resetMobileLogoutConfirmation(); });
window.addEventListener("popstate", resetMobileLogoutConfirmation);
window.addEventListener("pagehide", resetMobileLogoutConfirmation);
window.addEventListener("blur", resetMobileLogoutConfirmation);

function maybeStartBBDownLogin(login, options = {}) {
  // The settings view can render before the restored session is resolved.
  // Defer login side effects until Rust admits them; ordinary LAN QR rendering
  // uses the existing snapshot and needs no provider request.
  if (state.data?.session_flags?.startup_choice_pending) return;
  const loginState = String(login?.state || "idle");
  if (loginState !== "failed") state.bbdownExpiredRetryHandled = false;
  if (!state.cacheSettingsOpen || state.bbdownLoginRequesting || state.bbdownWebLoginRequesting || login?.logged_in) {
    return;
  }
  // Refresh only the backend's explicit expiry result. Network/API failures
  // remain manual, and a failed refresh cannot loop on the same snapshot.
  if (loginState === "failed" && login?.message === "二维码已过期，请重新生成"
    && !state.bbdownExpiredRetryHandled) {
    state.bbdownExpiredRetryHandled = true;
    void startBBDownLogin({ force: true });
    return;
  }
  const force = Boolean(options.force);
  // The mobile compact account page requires an explicit login action. Window
  // width alone must not disable the desktop Settings login workflow.
  if (!force && ["android", "ios"].includes(document.documentElement.dataset.hostPlatform)
    && globalThis.BilikaraHostLayout?.isPortrait?.()) return;
  if (!force && (loginState === "starting" || loginState === "waiting")) {
    return;
  }
  if (!force && loginState !== "idle" && !options.reopen) {
    return;
  }
  startBBDownLogin({ force });
}

async function startBBDownLogin(options = {}) {
  if (state.bbdownLoginRequesting || state.bbdownWebLoginRequesting) return;
  state.bbdownLoginRequesting = true;
  const controls = [elements.bbdownLoginButton, elements.bbdownLoginRefresh]
    .filter(Boolean).map(button => ({button, disabled: button.disabled}));
  for (const {button} of controls) {
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
  }
  // QR and browser login belong to the same generation. Remove the previous
  // link immediately, including while a manual or automatic refresh is pending.
  renderBBDownLogin(state.data?.bbdown?.login, { startIfNeeded: false });
  try {
    await apiPostStateSnapshot("/api/bbdown/login/start", {
      force: Boolean(options.force),
    });
    render();
  } catch (error) {
    setAppMessage(error.message, true);
  } finally {
    state.bbdownLoginRequesting = false;
    for (const {button, disabled} of controls) {
      button.disabled = disabled;
      button.removeAttribute("aria-busy");
    }
    renderBBDownLogin(state.data?.bbdown?.login, { startIfNeeded: false });
  }
}

function syncToolIndicator(indicator, state) {
  if (!indicator) {
    return;
  }
  const normalizedState = String(state || "idle");
  if (indicator.dataset.toolState === normalizedState) {
    return;
  }
  indicator.dataset.toolState = normalizedState;
  indicator.classList.remove("is-ready", "is-failed", "is-loading", "is-pending", "is-warning");
  setTextContent(indicator, "");
  if (normalizedState === "ready") {
    indicator.classList.add("is-ready");
  } else if (normalizedState === "failed" || normalizedState === "error") {
    indicator.classList.add("is-failed");
  } else if (normalizedState === "warning") {
    indicator.classList.add("is-warning");
  } else if (normalizedState === "checking" || normalizedState === "installing" || normalizedState === "loading") {
    indicator.classList.add("is-loading");
  } else {
    indicator.classList.add("is-pending");
  }
}

function aggregateToolStatusState(...services) {
  const states = services.map(service => String(service?.state || "idle"));
  if (states.includes("failed") || states.includes("error")) {
    return "failed";
  }
  if (states.includes("warning")) return "warning";
  if (states.every((stateValue) => stateValue === "ready")) {
    return "ready";
  }
  return "loading";
}

function frontendPlaybackMode(_mode) {
  return "local";
}

function formatQualityLabel(value) {
  const normalized = String(value || "").trim();
  const labels = {
    "1080P 高码率": t("quality.1080pHighBitrate"),
    "1080P 高帧率": t("quality.1080p60"),
    "1080P 高清": t("quality.1080p"),
    "720P 高清": t("quality.720p"),
    "480P 清晰": t("quality.480p"),
    "360P 流畅": t("quality.360p"),
  };
  return labels[normalized] || normalized;
}

function renderCacheSlider(cachePolicy) {
  const choices = Array.isArray(cachePolicy?.choices) && cachePolicy.choices.length
    ? cachePolicy.choices
    : [1, 2, 3, 4, 5];
  const minValue = Number(choices[0] || 1);
  const maxValue = Number(choices[choices.length - 1] || 5);
  const confirmedValue = Number(cachePolicy?.max_cache_items || minValue);
  const currentValue = state.cacheLimitDraftValue ?? confirmedValue;
  const signature = JSON.stringify({
    choices,
    currentValue,
    saving: state.cacheLimitSaving,
  });

  if (signature === state.cacheSliderRenderSignature) {
    return;
  }
  state.cacheSliderRenderSignature = signature;

  elements.cacheLimitSlider.min = String(minValue);
  elements.cacheLimitSlider.max = String(maxValue);
  elements.cacheLimitSlider.step = "1";
  elements.cacheLimitSlider.value = String(currentValue);
  elements.cacheLimitSlider.disabled = false;
  if (state.cacheLimitSaving) {
    elements.cacheLimitSlider.setAttribute("aria-busy", "true");
  } else {
    elements.cacheLimitSlider.removeAttribute("aria-busy");
  }
  updateCacheSliderFill(currentValue, minValue, maxValue);

  elements.cacheLimitScale.innerHTML = "";
  choices.forEach((choice) => {
    const mark = document.createElement("span");
    mark.textContent = String(choice);
    mark.classList.toggle("active", Number(choice) === currentValue);
    elements.cacheLimitScale.appendChild(mark);
  });
}

function renderAdvanceDelaySlider(playerSettings) {
  if (!elements.advanceDelaySlider) {
    return;
  }
  const confirmedValue = currentSongAdvanceDelaySeconds(playerSettings);
  const currentValue = state.advanceDelayDraftValue ?? confirmedValue;
  const signature = JSON.stringify({
    currentValue,
    saving: state.advanceDelaySaving,
  });

  if (signature === state.advanceDelaySliderRenderSignature) {
    return;
  }
  state.advanceDelaySliderRenderSignature = signature;

  elements.advanceDelaySlider.min = "1";
  elements.advanceDelaySlider.max = "5";
  elements.advanceDelaySlider.step = "1";
  elements.advanceDelaySlider.value = String(currentValue);
  elements.advanceDelaySlider.disabled = false;
  if (state.advanceDelaySaving) {
    elements.advanceDelaySlider.setAttribute("aria-busy", "true");
  } else {
    elements.advanceDelaySlider.removeAttribute("aria-busy");
  }
  updateAdvanceDelaySliderFill(currentValue);

  elements.advanceDelayScale.querySelectorAll("span").forEach((mark) => {
    mark.classList.toggle("active", Number(mark.textContent || "0") === currentValue);
  });
}

function updateAdvanceDelaySliderFill(value) {
  const min = 1;
  const max = 5;
  const current = Number(value);
  const ratio = max <= min ? 1 : (current - min) / (max - min);
  elements.advanceDelaySlider.style.setProperty("--slider-progress", `${ratio * 100}%`);
}

function renderCachePolicyControls(cachePolicy) {
  const rawChoices = Array.isArray(cachePolicy?.video_quality_choices)
    ? cachePolicy.video_quality_choices
    : [];
  const choices = rawChoices.length
    ? rawChoices.map((choice) => {
      if (typeof choice === "string") {
        return { value: choice, label: formatQualityLabel(choice) };
      }
      const value = String(choice?.value || "");
      return {
        value,
        label: formatQualityLabel(choice?.label || value),
      };
    }).filter((choice) => choice.value)
    : [
      { value: "1080P 高码率", label: t("quality.1080pHighBitrate") },
      { value: "1080P 高帧率", label: t("quality.1080p60") },
      { value: "1080P 高清", label: t("quality.1080p") },
      { value: "720P 高清", label: t("quality.720p") },
      { value: "480P 清晰", label: t("quality.480p") },
      { value: "360P 流畅", label: t("quality.360p") },
    ];
  const currentQuality = String(cachePolicy?.video_quality || choices[0]?.value || "1080P 高码率");
  const audioHires = Boolean(cachePolicy?.audio_hires);
  const resetOffsetOnNext = Boolean(cachePolicy?.reset_offset_on_next);
  const rawSourceChoices = Array.isArray(cachePolicy?.download_source_choices)
    ? cachePolicy.download_source_choices
    : [];
  const sourceChoices = rawSourceChoices.length
    ? rawSourceChoices.map((choice) => {
      if (typeof choice === "string") {
        return { value: choice, label: choice };
      }
      const value = String(choice?.value || "");
      return {
        value,
        label: String(choice?.label || value),
      };
    }).filter((choice) => choice.value)
    : [
      { value: "native", label: "Rust Native" },
      { value: "bbdown", label: "BBDown" },
      { value: "downkyi", label: "DownKyi (aria2c)" },
    ];
  const sourceOrder = new Map([["native", 0], ["bbdown", 1], ["downkyi", 2]]);
  sourceChoices.sort((left, right) => (
    (sourceOrder.get(left.value) ?? Number.MAX_SAFE_INTEGER)
      - (sourceOrder.get(right.value) ?? Number.MAX_SAFE_INTEGER)
  ));
  const currentDownloadSource = String(cachePolicy?.download_source || sourceChoices[0]?.value || "native");
  const signature = JSON.stringify({
    choices,
    currentQuality,
    sourceChoices,
    currentDownloadSource,
    audioHires,
    resetOffsetOnNext,
    saving: state.cachePolicySaving,
    downloadSourcePreparing: state.downloadSourcePreparing,
  });

  if (signature === state.cachePolicyControlRenderSignature) {
    return;
  }
  state.cachePolicyControlRenderSignature = signature;

  if (elements.cacheQualitySelect) {
    const choicesSignature = JSON.stringify(choices);
    if (elements.cacheQualitySelect.dataset.choicesSignature !== choicesSignature) {
      elements.cacheQualitySelect.innerHTML = "";
      choices.forEach((choice) => {
        const option = document.createElement("option");
        option.value = choice.value;
        option.textContent = choice.label;
        elements.cacheQualitySelect.appendChild(option);
      });
      elements.cacheQualitySelect.dataset.choicesSignature = choicesSignature;
    }
    elements.cacheQualitySelect.value = currentQuality;
    elements.cacheQualitySelect.disabled = state.cachePolicySaving;
  }

  if (elements.cacheDownloadSourceSelect) {
    const choicesSignature = JSON.stringify(sourceChoices);
    if (elements.cacheDownloadSourceSelect.dataset.choicesSignature !== choicesSignature) {
      elements.cacheDownloadSourceSelect.innerHTML = "";
      sourceChoices.forEach((choice) => {
        const option = document.createElement("option");
        option.value = choice.value;
        option.textContent = choice.label;
        elements.cacheDownloadSourceSelect.appendChild(option);
      });
      elements.cacheDownloadSourceSelect.dataset.choicesSignature = choicesSignature;
    }
    elements.cacheDownloadSourceSelect.value = currentDownloadSource;
    elements.cacheDownloadSourceSelect.disabled = state.cachePolicySaving || state.downloadSourcePreparing;
  }

  for (const select of [elements.cacheQualitySelect,elements.cacheDownloadSourceSelect]) window.BilikaraRuntimeSelect?.sync(select);

  if (elements.cacheHiresCheckbox) {
    elements.cacheHiresCheckbox.checked = audioHires;
    elements.cacheHiresCheckbox.disabled = state.cachePolicySaving;
  }

  if (elements.resetOffsetCheckbox) {
    elements.resetOffsetCheckbox.checked = resetOffsetOnNext;
    elements.resetOffsetCheckbox.disabled = state.cachePolicySaving;
  }
}

function isSafeHostSnapshotInteger(value, minimum = 0) {
  return Number.isSafeInteger(value) && value >= minimum;
}

function playbackProgramDescriptorsEqual(left, right) {
  if (left === null || right === null) {
    return left === right;
  }
  return Boolean(
    left
    && right
    && left.item_id === right.item_id
    && left.item_incarnation_id === right.item_incarnation_id
    && left.selected_audio_variant_id === right.selected_audio_variant_id
    && left.artifact_set_id === right.artifact_set_id
  );
}

function isValidHostMediaLocator(value) {
  if (typeof value !== "string" || !value.trim()) {
    return false;
  }
  try {
    const locator = new URL(value, window.location.href);
    if (locator.protocol !== "http:" && locator.protocol !== "https:") {
      return false;
    }
    const decodedPath = decodeURIComponent(locator.pathname);
    if (!decodedPath.startsWith("/media/")) {
      return false;
    }
    const segments = decodedPath.slice("/media/".length).split("/");
    return segments.length > 0
      && segments.every((segment) => segment && segment !== "." && segment !== "..");
  } catch {
    return false;
  }
}

function validatedHostSnapshotIdentity(snapshot) {
  if (!snapshot || typeof snapshot !== "object" || Array.isArray(snapshot)) {
    return null;
  }
  const stateRevision = snapshot.state_revision;
  const rustRevision = snapshot.revision;
  const playbackGeneration = snapshot.playback_generation;
  if (
    !isSafeHostSnapshotInteger(stateRevision)
    || !isSafeHostSnapshotInteger(rustRevision, 1)
    || !isSafeHostSnapshotInteger(playbackGeneration, 1)
    || !Object.hasOwn(snapshot, "playback_program")
    || !Object.hasOwn(snapshot, "current_item")
  ) {
    return null;
  }

  const program = snapshot.playback_program;
  const currentItem = snapshot.current_item;
  if ((program === null) !== (currentItem === null)) {
    return null;
  }
  if (program === null) {
    return { stateRevision, rustRevision, playbackGeneration, program: null };
  }
  if (
    typeof program !== "object"
    || Array.isArray(program)
    || Object.keys(program).length !== 4
    || !Object.hasOwn(program, "item_id")
    || !Object.hasOwn(program, "item_incarnation_id")
    || !Object.hasOwn(program, "selected_audio_variant_id")
    || !Object.hasOwn(program, "artifact_set_id")
    || typeof program.item_id !== "string"
    || !program.item_id
    || typeof program.item_incarnation_id !== "string"
    || !program.item_incarnation_id
    || typeof program.selected_audio_variant_id !== "string"
    || (program.artifact_set_id !== null
      && (typeof program.artifact_set_id !== "string" || !program.artifact_set_id))
    || !currentItem
    || typeof currentItem !== "object"
    || Array.isArray(currentItem)
    || currentItem.id !== program.item_id
    || currentItem.item_incarnation_id !== program.item_incarnation_id
    || currentItem.selected_audio_variant_id !== program.selected_audio_variant_id
    || typeof currentItem.artifact_set_id !== "string"
    || !Array.isArray(currentItem.audio_variants)
  ) {
    return null;
  }

  if (program.artifact_set_id === null) {
    if (
      currentItem.artifact_set_id
      || String(currentItem.video_media_url || "").trim()
      || currentItem.audio_variants.length > 0
    ) {
      return null;
    }
  } else {
    if (
      currentItem.artifact_set_id !== program.artifact_set_id
      || !isValidHostMediaLocator(currentItem.video_media_url)
    ) {
      return null;
    }
    const selectedVariants = currentItem.audio_variants.filter(
      (variant) => variant
        && typeof variant === "object"
        && !Array.isArray(variant)
        && variant.id === program.selected_audio_variant_id,
    );
    if (
      selectedVariants.length !== 1
      || !isValidHostMediaLocator(selectedVariants[0].audio_url)
    ) {
      return null;
    }
  }

  return { stateRevision, rustRevision, playbackGeneration, program };
}

const hostReadinessSnapshotFields = Object.freeze([
  "app",
  "remote_access",
  "bbdown",
  "ffmpeg",
  "cache_policy",
  "gatcha",
  "gatcha_pool_config",
  "gatcha_favlist_updated_at",
  "app_update",
]);

function hostReadinessSnapshotSignature(snapshot) {
  return JSON.stringify(Object.fromEntries(
    hostReadinessSnapshotFields.map((field) => [field, snapshot?.[field]]),
  ));
}

function mergeHostReadinessSnapshot(snapshot) {
  const merged = { ...state.data };
  hostReadinessSnapshotFields.forEach((field) => {
    if (Object.prototype.hasOwnProperty.call(snapshot, field)) {
      merged[field] = snapshot[field];
    }
  });
  return merged;
}

function acceptHostStateSnapshot(snapshot) {
  const next = validatedHostSnapshotIdentity(snapshot);
  if (!next) {
    return false;
  }
  const previousSnapshot = state.data;
  const current = state.data ? validatedHostSnapshotIdentity(state.data) : null;
  if (state.data && !current) {
    return false;
  }
  const sameProgram = current
    ? playbackProgramDescriptorsEqual(current.program, next.program)
    : false;
  let readinessOnly = false;
  if (current) {
    if (next.stateRevision < current.stateRevision) {
      return false;
    }
    if (next.stateRevision === current.stateRevision) {
      if (
        next.rustRevision !== current.rustRevision
        || next.playbackGeneration !== current.playbackGeneration
        || !sameProgram
      ) {
        return false;
      }
      if (hostReadinessSnapshotSignature(snapshot) === hostReadinessSnapshotSignature(state.data)) {
        return false;
      }
      snapshot = mergeHostReadinessSnapshot(snapshot);
      readinessOnly = true;
    }
    if (
      next.rustRevision < current.rustRevision
      || next.playbackGeneration < current.playbackGeneration
      || (next.rustRevision === current.rustRevision
        && (next.playbackGeneration !== current.playbackGeneration || !sameProgram))
      || (next.playbackGeneration === current.playbackGeneration && !sameProgram)
      || (next.playbackGeneration > current.playbackGeneration
        && next.rustRevision <= current.rustRevision)
    ) {
      return false;
    }
  }
  const loginFailure = [snapshot.current_item, ...(snapshot.playlist || [])].find((item) => {
    if (!item || item.cache_status !== "failed" || !String(item.cache_message).includes("下载需要登录 Bilibili")) return false;
    const previous = [state.data?.current_item, ...(state.data?.playlist || [])]
      .find((entry) => entry?.item_incarnation_id === item.item_incarnation_id);
    return !previous || previous.cache_status !== "failed" || previous.cache_message !== item.cache_message;
  });
  if (loginFailure) setAppMessage(localizedCacheMessage(loginFailure.cache_message, "failed"), true);
  globalThis.BilikaraPlayStats?.sync(state.data, snapshot);
  state.data = snapshot;
  globalThis.BilikaraNetworkDiagnostics?.sync(snapshot.network_diagnostics_enabled);
  const network = snapshot.network;
  if (Number.isSafeInteger(network?.generation)) {
    globalThis.BilikaraInternetRemoteHost?.syncNetworkGeneration(network.generation);
    const port = network.port;
    if (port?.status === "fallback" && Number.isInteger(port.previous) && Number.isInteger(port.value)) {
      const pair = `${port.previous}/${port.value}`;
      if (state.networkPortFallbackSeen !== pair) {
        state.networkPortFallbackSeen = pair;
        setAppMessage(t("network.portFallback", {previous: port.previous, port: port.value}));
      }
    }
  }
  const volumeControl = globalThis.BilikaraVolumeControl;
  if (!volumeControl?.receiverMode(snapshot.media_output) ||
      volumeControl.receiverConnection(snapshot.media_output) !== state.receiverVolumeDraft?.connection) {
    state.receiverVolumeDraft = null;
  }
  state.performanceRecording?.controlsChanged();
  if (snapshot.startup_warning && state.startupWarningSeen !== snapshot.startup_warning) {
    state.startupWarningSeen = snapshot.startup_warning;
    setAppMessage(snapshot.startup_warning, true);
  }
  if (previousSnapshot?.current_item?.item_incarnation_id !== snapshot.current_item?.item_incarnation_id) {
    state.playerSettingsEchoSuppressUntil = 0;
    state.volumeSaveSeq += 1;
    state.pendingPlayerKeyShift = null;
    syncLocalPlayerSettingsFromSnapshot(snapshot.player_settings);
    if (globalThis.BilikaraVolumeControl?.receiverConnection(snapshot.media_output) == null) {
      globalThis.BilikaraVolumeControl?.resetForSong(elements.volumeSlider, snapshot.player_settings.volume_percent);
    }
  }
  if (readinessOnly) {
    return true;
  }
  maybeShowIncomingRequestToast(previousSnapshot, snapshot);
  if (
    !current
    || next.playbackGeneration !== current.playbackGeneration
    || !sameProgram
  ) {
    maybeShowSongTransitionOverlay(previousSnapshot, snapshot);
    scheduleAcceptedHostPlaybackProgramReconciliation(
      next.playbackGeneration,
      next.program,
    );
  }
  return true;
}

function scheduleAcceptedHostPlaybackProgramReconciliation(
  playbackGeneration,
  playbackProgram,
) {
  const pending = state.pendingHostPlaybackProgramReconciliation;
  if (
    pending
    && pending.playbackGeneration === playbackGeneration
    && playbackProgramDescriptorsEqual(pending.playbackProgram, playbackProgram)
  ) {
    return false;
  }
  const reconciliation = { playbackGeneration, playbackProgram };
  state.pendingHostPlaybackProgramReconciliation = reconciliation;
  queueMicrotask(() => {
    if (state.pendingHostPlaybackProgramReconciliation !== reconciliation) {
      return;
    }
    state.pendingHostPlaybackProgramReconciliation = null;
    const accepted = validatedHostSnapshotIdentity(state.data);
    if (
      !accepted
      || accepted.playbackGeneration !== playbackGeneration
      || !playbackProgramDescriptorsEqual(accepted.program, playbackProgram)
    ) {
      return;
    }
    const session = state.hostPlaybackSession;
    if (
      session
      && session.playbackGeneration === playbackGeneration
      && playbackProgramDescriptorsEqual(session.playbackProgram, playbackProgram)
      && isCurrentHostPlaybackSession(session)
    ) {
      return;
    }
    renderPlayer(
      state.data?.current_item ?? null,
      frontendPlaybackMode(state.data?.playback_mode),
    );
    // A snapshot render may precede this microtask's media mount. Only consume
    // its transition once the matching session can actually own the countdown.
    if (typeof flushPendingSongTransitionOverlay === "function") {
      flushPendingSongTransitionOverlay();
    }
  });
  return true;
}

async function apiPostStateSnapshot(url, payload = {}, options = {}) {
  const { onAccepted, ...requestOptions } = options;
  const accepted = acceptHostStateSnapshot(await apiPost(url, payload, requestOptions));
  if (accepted && typeof onAccepted === "function") {
    onAccepted();
  }
  return accepted;
}

async function apiPostExactStateCommand(url, payload = {}, options = {}) {
  const { onAccepted, ...requestOptions } = options;
  const envelope = await apiPost(url, payload, {
    ...requestOptions,
    returnEnvelope: true,
  });
  const snapshotAccepted = acceptHostStateSnapshot(envelope.data);
  if (snapshotAccepted && typeof onAccepted === "function") {
    onAccepted();
  }
  return {
    snapshotAccepted,
    commandApplied: envelope.stale !== true,
  };
}

function syncCachePanelVisibility(options = {}) {
  if (globalThis.BilikaraHostLayout?.settingsEmbedded()) state.cacheSettingsOpen = true;
  const expanded = String(state.cacheSettingsOpen);
  if (elements.cacheSettingsToggle.getAttribute("aria-expanded") !== expanded) {
    elements.cacheSettingsToggle.setAttribute("aria-expanded", expanded);
  }
  // In a phone page this is resident content, not the desktop popover. Its
  // ancestor owns visibility, including while Settings reveals My on return.
  const phoneEmbedded = globalThis.BilikaraHostLayout?.isPortrait?.()
    && elements.cachePanel.closest("#android-settings-slot");
  setClassToggle(elements.cachePanel, "hidden", !state.cacheSettingsOpen && !phoneEmbedded);
  maybeStartBBDownLogin(state.data?.bbdown?.login, {
    force: Boolean(options.forceLoginRefresh),
    reopen: Boolean(options.reopen),
  });
  if (state.cacheSettingsOpen && typeof scheduleTopControlPopoverPositionSync === "function") {
    scheduleTopControlPopoverPositionSync();
  }
}

function syncPresentationPanelVisibility() {
  const expanded = String(state.presentationSettingsOpen);
  if (elements.presentationSettingsToggle?.getAttribute("aria-expanded") !== expanded) {
    elements.presentationSettingsToggle?.setAttribute("aria-expanded", expanded);
  }
  setClassToggle(
    elements.presentationSettingsPanel,
    "hidden",
    !state.presentationSettingsOpen,
  );
  if (state.presentationSettingsOpen && typeof scheduleTopControlPopoverPositionSync === "function") {
    scheduleTopControlPopoverPositionSync();
  } else if (!state.presentationSettingsOpen) {
    dismissPresentationDisplayIdentifiers();
  }
}

let currentQueueDefer = null;

function renderQueueCurrent(currentItem) {
  currentQueueDefer?.sync();
  if (!currentItem) {
    const signature = `empty|${state.language}`;
    if (signature === state.queueCurrentRenderSignature) {
      return;
    }
    state.queueCurrentRenderSignature = signature;
    setClassToggle(elements.queueCurrent, "hidden", true);
    if (elements.queueCurrent.dataset.state !== "idle") {
      elements.queueCurrent.dataset.state = "idle";
    }
    setTextContent(elements.queueCurrentTag, t("status.playing"));
    setTextContent(elements.queueCurrentTitle, t("player.noSong"));
    setElementTitle(elements.queueCurrentTitle, "");
    setTextContent(elements.queueCurrentCacheDetail, "");
    setClassToggle(elements.queueCurrentCacheDetail, "hidden", true);
    setElementTitle(elements.queueCurrentCacheDetail, "");
    setClassToggle(elements.queueCurrentRetry, "hidden", true);
    elements.queueCurrentRetry.removeAttribute("data-id");
    return;
  }

  const currentState = currentStatusForItem(currentItem);
  const requesterText = requesterBadgeText(currentItem.requester_name);
  const cacheDetailText = queueCurrentCacheDetailForItem(currentItem, currentState.state);
  const signature = JSON.stringify({
    id: currentItem.id,
    state: currentState.state,
    label: currentState.label,
    title: currentItem.display_title,
    requesterText,
    cacheDetailText,
    cacheProgress: currentItem.cache_progress,
    cacheSizeBytes: currentItem.cache_size_bytes,
    cacheDownloadCurrent: currentItem.cache_download_current_bytes,
    cacheDownloadTotal: currentItem.cache_download_total_bytes,
    cacheDownloadTracks: currentItem.cache_download_tracks || [],
    language: state.language,
  });

  if (signature !== state.queueCurrentRenderSignature) {
    state.queueCurrentRenderSignature = signature;
    setClassToggle(elements.queueCurrent, "hidden", false);
    if (elements.queueCurrent.dataset.state !== currentState.state) {
      elements.queueCurrent.dataset.state = currentState.state;
    }
    setTextContent(elements.queueCurrentTag, currentState.label);
    setTextContent(elements.queueCurrentTitle, currentItem.display_title);
    setElementTitle(elements.queueCurrentTitle, ownerTooltipForEntry(currentItem));
    setTextContent(elements.queueCurrentRequester, requesterText);
    setClassToggle(elements.queueCurrentRequester, "hidden", !requesterText);
    setTextContent(elements.queueCurrentCacheDetail, cacheDetailText);
    setClassToggle(elements.queueCurrentCacheDetail, "hidden", !cacheDetailText);
    setElementTitle(elements.queueCurrentCacheDetail, cacheDetailText);

    setClassToggle(elements.queueCurrentProgressBadge, "idle", currentState.state === "pending");
    setClassToggle(elements.queueCurrentProgressBadge, "active", currentState.state === "caching");
    setClassToggle(elements.queueCurrentProgressBadge, "ready", currentState.state === "playing");
    setClassToggle(elements.queueCurrentProgressBadge, "failed", currentState.state === "failed");
    syncCacheProgressBadge(elements.queueCurrentProgressBadge, currentItem, currentState.state === "caching");
  }

  syncRetryButton(elements.queueCurrentRetry, currentItem);
}

function currentStatusForItem(item) {
  if (!item) {
    return { state: "idle", label: t("status.playing") };
  }
  if (item.cache_status === "ready") {
    return { state: "playing", label: t("status.playing") };
  }
  if (item.cache_status === "failed") {
    return { state: "failed", label: t("status.failed") };
  }
  const progressPercent = cacheProgressPercentForItem(item);
  if (progressPercent !== null) {
    return { state: "caching", label: `${progressPercent}%` };
  }
  const size = Number(item.cache_size_bytes || 0);
  if (size > 0) {
    return { state: "caching", label: formatCompactBytes(size) };
  }
  if (item.cache_status === "downloading") {
    return { state: "caching", label: t("status.caching") };
  }
  return { state: "pending", label: t("status.pendingCache") };
}

function normalizedCacheDownloadTracks(item) {
  if (!Array.isArray(item?.cache_download_tracks)) {
    return [];
  }
  return item.cache_download_tracks
    .filter((track) => track && typeof track === "object")
    .map((track) => ({ ...track }))
    .sort((left, right) => Number(left.order || 0) - Number(right.order || 0));
}

function cacheProgressBytesLabel(currentBytes, targetBytes) {
  const current = Math.max(0, Number(currentBytes || 0));
  const target = Math.max(0, Number(targetBytes || 0));
  if (target > 0) {
    return `${formatBytes(Math.min(current, target))} / ${formatBytes(target)}`;
  }
  return `${formatBytes(current)} / ${t("cache.estimating")}`;
}

function cacheTrackDetailTextForItem(item) {
  const tracks = normalizedCacheDownloadTracks(item);
  if (!tracks.length) {
    return "";
  }

  let totalCurrent = 0;
  let totalTarget = 0;
  let allTargetsKnown = true;
  tracks.forEach((track) => {
    const current = Math.max(0, Number(track.current_bytes || 0));
    const target = Math.max(0, Number(track.target_bytes || 0));
    if (target > 0) {
      totalCurrent += Math.min(current, target);
      totalTarget += target;
    } else {
      totalCurrent += current;
      allTargetsKnown = false;
    }
  });

  const lines = [
    `${t("cache.total")}：${allTargetsKnown && totalTarget > 0
      ? `${formatBytes(totalCurrent)} / ${formatBytes(totalTarget)}`
      : `${formatBytes(totalCurrent)} / ${t("cache.estimating")}`}`,
  ];
  tracks.forEach((track, index) => {
    const label = String(track.label || `Track ${index + 1}`).trim() || `Track ${index + 1}`;
    lines.push(`${label}：${cacheProgressBytesLabel(track.current_bytes, track.target_bytes)}`);
  });
  return lines.join("\n");
}

function hostCacheDetailTextForItem(item) {
  if (!item) {
    return "";
  }
  if (item.cache_status === "ready") {
    return "";
  }
  if (item.cache_status === "downloading") {
    return cacheTrackDetailTextForItem(item)
      || localizedCacheMessageLines(item.cache_message, item.cache_status)
      || t("status.caching");
  }
  return localizedCacheMessageLines(item.cache_message, item.cache_status)
    || (item.cache_status === "failed" ? t("cache.failed") : t("status.pendingCache"));
}

function queueCurrentCacheDetailForItem(item, currentState) {
  return "";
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

  const normalizedPages = Array.isArray(pages) && pages.length
    ? pages
    : [Number(item.page || 1)];

  return normalizedPages
    .map((page, index) => {
      const numericPage = Number(page || 0);
      if (!numericPage) {
        return null;
      }
      const label = String(parts?.[index] || item.part_title || `P${numericPage}`).trim() || `P${numericPage}`;
      return {
        page: numericPage,
        label,
        duration: Number(durations?.[index] || 0),
        id: variantIdForLabel(numericPage, label, index),
        bound: Array.isArray(item.selected_pages)
          ? item.selected_pages.some((selectedPage) => Number(selectedPage) === numericPage)
          : numericPage === Number(item.page || 0),
      };
    })
    .filter(Boolean);
}

function partOptionsForItem(item) {
  const availableParts = availablePartEntriesForItem(item);
  if (!availableParts.length) {
    return [];
  }

  const cachedVariants = [...audioVariantsForItem(item), ...(window.BilikaraPartSelector?.supplementVariants(state.data, item) || [])];
  const cachedVariantsById = new Map(
    cachedVariants.map((variant) => [String(variant.id || "").trim(), variant]),
  );

  return availableParts.map((entry) => {
    const cachedVariant = cachedVariantForPartEntry(entry, cachedVariantsById, cachedVariants);
    return {
      ...entry,
      bound: entry.bound || Boolean(cachedVariant),
      id: String(cachedVariant?.id || entry.id || "").trim(),
      audio_url: String(cachedVariant?.audio_url || ""),
      // LEGACY: cachedVariant.media_url used to point to a muxed MP4 variant.
      // The host player now uses video_media_url + audio_url split playback.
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
  if (selectedId) {
    const selected = variants.find((variant) => variant.id === selectedId);
    if (selected) {
      return selected;
    }
  }
  if (item && Array.isArray(item.selected_pages) && Array.isArray(item.selected_parts)) {
    const currentPage = Number(item.page || 0);
    const pageIndex = item.selected_pages.findIndex((page) => Number(page) === currentPage);
    if (pageIndex >= 0 && pageIndex < variants.length) {
      return variants[pageIndex];
    }
  }
  return variants[0];
}

// LEGACY: single-file/muxed playback helper. Current local playback reads
// selectedVideoUrlForItem() and selectedAudioUrlForItem() separately.
// function selectedMediaUrlForItem(item) {
//   const selectedVariant = selectedAudioVariantForItem(item);
//   return String(selectedVariant?.media_url || "").trim();
// }

function selectedVideoUrlForItem(item) {
  return String(item?.video_media_url || "").trim();
}

function selectedAudioUrlForItem(item) {
  const selectedVariant = selectedAudioVariantForItem(item);
  return String(selectedVariant?.audio_url || "").trim();
}
function serverAvOffsetMs(playerSettings = state.data?.player_settings) {
  return Number(playerSettings?.av_delay?.effective_delay_ms ?? playerSettings?.av_offset_ms ?? 0);
}

function currentAvOffsetMs() {
  return serverAvOffsetMs();
}

function currentAvOffsetSeconds() {
  return currentAvOffsetMs() / 1000;
}

function currentSongAdvanceDelaySeconds(playerSettings = state.data?.player_settings) {
  const rawValue = Number(playerSettings?.song_advance_delay_seconds ?? defaultSongAdvanceDelaySeconds);
  if (!Number.isFinite(rawValue)) {
    return defaultSongAdvanceDelaySeconds;
  }
  return Math.max(0, Math.min(maxSongAdvanceDelaySeconds, Math.round(rawValue)));
}

function queuedNextItem() {
  const playlist = state.data?.playlist;
  return Array.isArray(playlist) && playlist.length ? playlist[0] : null;
}

function currentItemIdFromData(data) {
  return String(data?.current_item?.id || "");
}

function durationSecondsForItem(item) {
  if (!item) {
    return 0;
  }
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

function formatDurationSeconds(seconds) {
  const normalizedSeconds = Math.max(0, Math.round(Number(seconds || 0)));
  if (!normalizedSeconds) {
    return "—";
  }
  const minutes = Math.floor(normalizedSeconds / 60);
  const restSeconds = normalizedSeconds % 60;
  return `${minutes}:${String(restSeconds).padStart(2, "0")}`;
}

function escapeRegExpText(text) {
  return String(text || "").replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function delayOverlayTitleForItem(item, fallback = t("player.untitledSong")) {
  let originalTitle = String(item?.display_title || item?.title || "").trim();
  let title = originalTitle;
  const partCandidates = [
    item?.part_title,
    ...(Array.isArray(item?.selected_parts) ? item.selected_parts : []),
  ]
    .map((part) => String(part || "").trim())
    .filter(Boolean);
  for (const partTitle of partCandidates) {
    const escapedPart = escapeRegExpText(partTitle);
    title = title
      .replace(new RegExp(`\\s*(?:-|–|—|·|\\||/)?\\s*${escapedPart}\\s*$`, "i"), "")
      .trim();
  }
  return title || originalTitle || fallback;
}

function manualTransitionOverlaySeconds(data = state.data) {
  return currentSongAdvanceDelaySeconds(data?.player_settings);
}

function clampMediaTime(media, nextTime) {
  const target = Math.max(0, Number(nextTime || 0));
  if (!Number.isFinite(media?.duration) || !(media.duration > 0)) {
    return target;
  }
  return Math.min(target, Number(media.duration));
}

function setMediaCurrentTime(media, nextTime, toleranceSeconds = localPlayerForceSyncEpsilonSeconds, resumeWanted = undefined) {
  if (!media) {
    return false;
  }
  const target = clampMediaTime(media, nextTime);
  const currentTime = Number(media.bilikaraAudioClock?.time() ?? media.currentTime ?? 0);
  if (Number.isFinite(currentTime) && Math.abs(currentTime - target) <= toleranceSeconds
    && !media.bilikaraAudioClock?.needsReposition) {
    return false;
  }
  try {
    if (media.bilikaraAudioClock) return media.bilikaraAudioClock.seek(target, resumeWanted);
    media.currentTime = target;
    return true;
  } catch {
    return false;
  }
}

function clearSplitPlaybackStartupWatchdog(session = state.hostPlaybackSession) {
  if (!session?.startupWatchdogTimer) {
    return;
  }
  window.clearTimeout(session.startupWatchdogTimer);
  session.startupWatchdogTimer = null;
}

function clearLocalPlayerSyncTimer(session = state.hostPlaybackSession) {
  if (!session) {
    return;
  }
  clearSplitAudioClockRecovery(session);
  if (session.syncTimer) {
    window.clearInterval(session.syncTimer);
    session.syncTimer = null;
  }
  if (session.startupTimer) {
    window.clearTimeout(session.startupTimer);
    session.startupTimer = null;
  }
  if (session.webkitRetryTimer) {
    window.clearTimeout(session.webkitRetryTimer);
    session.webkitRetryTimer = null;
  }
  if (session.hiddenPauseTimer) {
    window.clearTimeout(session.hiddenPauseTimer);
    session.hiddenPauseTimer = null;
  }
  clearSplitPlaybackStartupWatchdog(session);
}

function clearLocalPlayerEventListeners(session = state.hostPlaybackSession) {
  const cleanups = Array.isArray(session?.eventCleanups) ? session.eventCleanups : [];
  cleanups.splice(0).forEach((cleanup) => {
    try {
      cleanup();
    } catch {
      // The media element may already have been detached.
    }
  });
}

function addMountedPlayerListener(media, eventName, listener, options) {
  const session = state.hostPlaybackSession;
  if (
    !isCurrentHostPlaybackSession(session)
    || (media !== session.video && media !== session.audio)
  ) {
    return false;
  }
  const guardedListener = (event) => {
    if (
      !isCurrentHostPlaybackSession(session, session.video, session.audio)
      || (media !== session.video && media !== session.audio)
    ) {
      return;
    }
    listener.call(media, event);
  };
  media.addEventListener(eventName, guardedListener, options);
  session.eventCleanups.push(() => {
    media.removeEventListener(eventName, guardedListener, options);
  });
  return true;
}

function takeLocalPlayerSeekCompletion(session) {
  if (!session) {
    return null;
  }
  if (session.seekSettleTimer) {
    window.clearTimeout(session.seekSettleTimer);
    session.seekSettleTimer = null;
  }
  const completion = session.seekSettleCallback;
  session.seekSettleCallback = null;
  session.presentationFeedbackSeekTarget = null;
  session.seekSettling = false;
  session.seekResumeAfterSettle = false;
  session.seekSettleStartedAt = 0;
  session.seekResumePending = false;
  session.seekUpdatesLogicalIntent = true;
  return completion;
}

function clearLocalPlayerSeekState(session = state.hostPlaybackSession) {
  clearSplitAudioClockRecovery(session);
  const completion = takeLocalPlayerSeekCompletion(session);
  if (typeof completion === "function") {
    try {
      completion(false);
    } catch {
      // Session retirement must finish even if a local completion observer fails.
    }
  }
}

function playerDelayOverlay() {
  return Array.from(elements.playerFrame?.children || []).find(
    (child) => child.classList?.contains("player-delay-overlay"),
  ) || null;
}

function ensurePlayerDelayOverlay() {
  let overlay = playerDelayOverlay();
  if (overlay) {
    return overlay;
  }
  const renderer = presentationRendererApi();
  if (!renderer) {
    return null;
  }
  overlay = renderer.ensureOverlay(elements.playerFrame, {
    countdownLabel: t("player.advanceCountdown"),
  });
  return overlay;
}

function resumeMountedPlayerAfterOverlay(itemId, generation, session) {
  if (
    !isCurrentHostPlaybackSession(session, session?.video, session?.audio)
  ) {
    return false;
  }
  const currentItemId = currentItemIdFromData(state.data);
  if (
    generation !== state.manualTransitionHoldGeneration
    || itemId !== state.manualTransitionHoldItemId
    || itemId !== currentItemId
  ) {
    const { video, audio } = activeLocalPlayerElements();
    if (video && audio) {
      reportSplitSyncDiagnostic(itemId, video, audio, "stale-callback", true);
    }
    return false;
  }
  clearLocalAdvanceDelay({ resetInFlight: true, hideOverlay: true });
  const { video, audio } = activeLocalPlayerElements();
  if (
    !video
    || !audio
    || String(video.dataset.playerItemId || "") !== itemId
  ) {
    return false;
  }
  session.logicalPlayIntent = true;
  state.localShouldBePlaying = true;
  if (!session.readyCommitted) {
    return true;
  }
  if (!session.initialIntentApplied) {
    return applyInitialHostPlaybackIntent(session, video, audio);
  }
  if (state.localPlaybackStartState === "established") {
    setSplitPlaybackIntent(video, audio, true);
  } else if (
    state.localPlaybackStartState !== "needs-user-gesture"
    && state.localPlaybackStartState !== "startup-failed"
  ) {
    startSplitPlaybackPair(video, audio);
  } else {
    updateSplitPlaybackStartOverlay(video, audio);
  }
  return true;
}

function shouldHoldCurrentItemForTransition(item = state.data?.current_item) {
  const normalizedItemId = String(item?.id || item || "");
  return Boolean(
    normalizedItemId
    && (
      currentItemIdFromData(state.pendingSongTransitionOverlayData) === normalizedItemId
      || (
        state.manualTransitionHoldGeneration > 0
        && state.manualTransitionHoldItemId === normalizedItemId
      )
      || (
        state.localAdvanceDelayDeadline > 0
        && state.localAdvanceDelayItemId === normalizedItemId
      )
    ),
  );
}

function isLocalAdvanceHoldingItem(itemId) {
  return shouldHoldCurrentItemForTransition(String(itemId || ""));
}

function registerManualTransitionHold(itemId) {
  const normalizedItemId = String(itemId || "");
  if (!normalizedItemId) {
    return 0;
  }
  if (
    state.manualTransitionHoldItemId === normalizedItemId
    && state.manualTransitionHoldGeneration > 0
  ) {
    state.localShouldBePlaying = false;
    return state.manualTransitionHoldGeneration;
  }
  state.songTransitionGeneration += 1;
  state.manualTransitionHoldGeneration = state.songTransitionGeneration;
  state.manualTransitionHoldItemId = normalizedItemId;
  state.localShouldBePlaying = false;
  return state.manualTransitionHoldGeneration;
}

function stopMountedPlayerForAdvanceDelay(itemId) {
  if (!isLocalAdvanceHoldingItem(itemId)) {
    return;
  }
  state.localShouldBePlaying = false;
  clearLocalPlayerSeekState();

  const { video, audio } = activeLocalPlayerElements();
  audio?.bilikaraPitch?.reset();
  if (audio && !audio.paused) {
    audio.pause();
  }
  if (video && !video.paused) {
    video.pause();
  }
}

function setPlayerDelayOverlayVisible(overlay) {
  if (!overlay) {
    return;
  }
  if (state.localAdvanceOverlayHideTimer) {
    window.clearTimeout(state.localAdvanceOverlayHideTimer);
    state.localAdvanceOverlayHideTimer = null;
  }
  if (
    !overlay.classList.contains("hidden")
    && (
      overlay.classList.contains("is-visible")
      || overlay.classList.contains("is-entering")
    )
  ) {
    return;
  }
  overlay.classList.remove("is-visible", "is-leaving");
  overlay.classList.remove("hidden");
  overlay.setAttribute("aria-hidden", "false");
  // Force the browser to commit the hidden/base style so the following class
  // change always starts an animation.
  overlay.getBoundingClientRect();
  overlay.classList.add("is-entering");
  let showTimer = null;
  showTimer = window.setTimeout(() => {
    if (state.localAdvanceOverlayHideTimer !== showTimer) {
      return;
    }
    overlay.classList.remove("is-entering");
    overlay.classList.add("is-visible");
    state.localAdvanceOverlayHideTimer = null;
  }, localAdvanceOverlayFadeMs);
  state.localAdvanceOverlayHideTimer = showTimer;
}

function hidePlayerDelayOverlay({ onHidden = null } = {}) {
  const overlay = playerDelayOverlay();
  if (!overlay) {
    if (typeof onHidden === "function") {
      onHidden();
    }
    return;
  }
  if (overlay.classList.contains("hidden")) {
    if (typeof onHidden === "function") {
      onHidden();
    }
    return;
  }
  if (state.localAdvanceOverlayHideTimer) {
    window.clearTimeout(state.localAdvanceOverlayHideTimer);
  }
  overlay.classList.remove("hidden", "is-entering", "is-leaving");
  overlay.classList.add("is-visible");
  overlay.setAttribute("aria-hidden", "false");
  // Same idea as show: make sure the visible style is committed before
  // entering the leaving animation.
  overlay.getBoundingClientRect();
  overlay.classList.remove("is-visible");
  overlay.classList.add("is-leaving");
  let hideTimer = null;
  hideTimer = window.setTimeout(() => {
    if (state.localAdvanceOverlayHideTimer !== hideTimer) {
      return;
    }
    overlay.classList.remove("is-leaving", "is-entering", "is-visible");
    overlay.classList.add("hidden");
    overlay.setAttribute("aria-hidden", "true");
    state.localAdvanceOverlayHideTimer = null;
    if (typeof onHidden === "function") {
      onHidden();
    }
  }, localAdvanceOverlayFadeMs);
  state.localAdvanceOverlayHideTimer = hideTimer;
}

function showSongTransitionOverlayForData(
  data,
  generation = 0,
  { preserveDeadline = false } = {},
) {
  if (!data) {
    return;
  }
  const playlist = Array.isArray(data.playlist) ? data.playlist : [];
  const primaryItem = data.current_item || playlist[0] || null;
  if (!primaryItem) {
    return;
  }
  const session = state.hostPlaybackSession;
  if (
    !isCurrentHostPlaybackSession(session, session?.video, session?.audio)
    || String(session.video?.dataset?.playerItemId || "") !== String(primaryItem.id || "")
  ) {
    return;
  }
  const delaySeconds = manualTransitionOverlaySeconds(data);
  const itemId = String(primaryItem.id || "");
  if (delaySeconds <= 0) {
    if (
      itemId === state.manualTransitionHoldItemId
      && (!generation || generation === state.manualTransitionHoldGeneration)
    ) {
      clearLocalAdvanceDelay({ resetInFlight: true });
    }
    return;
  }
  const reuseTiming = Boolean(
    preserveDeadline
    && generation > 0
    && generation === state.manualTransitionHoldGeneration
    && itemId === state.manualTransitionHoldItemId
    && itemId === state.localAdvanceDelayItemId
    && state.localAdvanceDelayDeadline > 0
  );
  const preservedStartAt = Number(state.localAdvanceDelayStartAt || 0);
  const preservedDeadline = Number(state.localAdvanceDelayDeadline || 0);
  const preservedDurationMs = Number(state.localAdvanceOverlayDurationMs || 0);
  clearLocalAdvanceDelay({ resetInFlight: true, hideOverlay: false });
  const token = state.localAdvanceDelayToken;
  const activeGeneration = generation || registerManualTransitionHold(itemId);

  state.localAdvanceOverlayPrimaryItem = primaryItem;
  state.localAdvanceOverlayFollowItems = data.current_item ? playlist : playlist.slice(1);
  state.localAdvanceOverlayTotalCount = (data.current_item ? 1 : 0) + playlist.length;
  state.localAdvanceDelayItemId = itemId;
  state.manualTransitionHoldItemId = itemId;
  state.manualTransitionHoldGeneration = activeGeneration;
  state.localAdvanceInFlight = true;
  state.localShouldBePlaying = false;
  if (reuseTiming) {
    state.localAdvanceOverlayDurationMs = preservedDurationMs;
    state.localAdvanceDelayStartAt = preservedStartAt;
    state.localAdvanceDelayDeadline = preservedDeadline;
  } else {
    state.localAdvanceOverlayDurationMs = delaySeconds * 1000;
    state.localAdvanceDelayStartAt = Date.now() + localAdvanceOverlayFadeMs;
    state.localAdvanceDelayDeadline = state.localAdvanceDelayStartAt + state.localAdvanceOverlayDurationMs;
  }
  updateLocalAdvanceDelayOverlay(session);
  let countdownTimer = null;
  countdownTimer = window.setInterval(() => {
    if (
      state.localAdvanceCountdownTimer !== countdownTimer
      || !isCurrentHostPlaybackSession(session, session.video, session.audio)
    ) {
      return;
    }
    updateLocalAdvanceDelayOverlay(session);
  }, 250);
  state.localAdvanceCountdownTimer = countdownTimer;
  let delayTimer = null;
  delayTimer = window.setTimeout(() => {
    if (
      state.localAdvanceDelayTimer === delayTimer
      && state.localAdvanceDelayToken === token
      && state.manualTransitionHoldGeneration === activeGeneration
      && state.manualTransitionHoldItemId === itemId
      && isCurrentHostPlaybackSession(session, session.video, session.audio)
    ) {
      updateLocalAdvanceDelayOverlay(session);
      state.localAdvanceDelayTimer = null;
      if (state.localAdvanceCountdownTimer) {
        window.clearInterval(state.localAdvanceCountdownTimer);
        state.localAdvanceCountdownTimer = null;
      }
      hidePlayerDelayOverlay({
        onHidden: () => resumeMountedPlayerAfterOverlay(itemId, activeGeneration, session),
      });
    }
  }, Math.max(0, state.localAdvanceDelayDeadline - Date.now()));
  state.localAdvanceDelayTimer = delayTimer;
}

function maybeShowSongTransitionOverlay(previousData, nextData, { force = false, generation = 0 } = {}) {
  const defer = state.immediateDeferTransition;
  if (defer
    && previousData?.playback_generation === defer.playback_generation
    && nextData?.playback_generation > defer.playback_generation
    && nextData.current_item?.id === defer.expected_playlist_item_ids[0]
    && nextData.playlist?.some(item => item.id === defer.item_id
      && item.item_incarnation_id === defer.expected_item_incarnation_id)) {
    // This explicit gesture starts B immediately, even if ordinary Next uses
    // a countdown. Admission precedes the POST so an SSE-first response works.
    state.immediateDeferTransition = null;
    clearLocalAdvanceDelay({ resetInFlight: true });
    return;
  }
  if (!nextData) {
    return;
  }
  const previousId = currentItemIdFromData(previousData);
  const nextId = currentItemIdFromData(nextData);
  if (!nextId || (!force && previousId === nextId)) {
    return;
  }
  // Until the shell reports whether this launch returns from Remote, arm no
  // countdown that could start a song the return keeps paused. The startup
  // reader arms it once afterwards; a launch that cannot learn this stays put.
  if (!force && globalThis.BilikaraAndroidPlatform?.remoteMode?.awaitingStartup) {
    if (!state.remoteModeDeferredTransition) state.remoteModeDeferredTransition = {previousData: previousData ?? null};
    return;
  }
  // Returning from Remote continues the paused song. Its first snapshot is not
  // a new song: arming the advance countdown would start it automatically.
  if (!force && nextId === state.remoteModePausedItem) {
    return;
  }
  // A delayed command response must not reclaim a completed or superseded hold.
  // Snapshot acceptance already registers transitions for newly observed songs.
  if (
    generation > 0
    && (
      generation !== state.manualTransitionHoldGeneration
      || nextId !== state.manualTransitionHoldItemId
    )
  ) {
    return;
  }
  if (
    currentItemIdFromData(state.pendingSongTransitionOverlayData) === nextId
    || (
      state.localAdvanceDelayItemId === nextId
      && hasLocalAdvanceDelayOverlay()
    )
  ) {
    return;
  }
  const transitionKey = `${nextId}|${Number(nextData.state_revision || 0)}`;
  if (!force && state.lastSongTransitionOverlayKey === transitionKey) {
    return;
  }
  state.lastSongTransitionOverlayKey = transitionKey;
  if (manualTransitionOverlaySeconds(nextData) <= 0) {
    if (nextId === state.manualTransitionHoldItemId) {
      clearLocalAdvanceDelay({ resetInFlight: true });
    }
    return;
  }
  const activeGeneration = generation || registerManualTransitionHold(nextId);
  state.manualTransitionHoldItemId = nextId;
  state.manualTransitionHoldGeneration = activeGeneration;
  state.localShouldBePlaying = false;
  state.pendingSongTransitionOverlayData = nextData;
  state.pendingSongTransitionGeneration = activeGeneration;
}

function hasPendingSongTransitionOverlayForItem(item) {
  const itemId = String(item?.id || "");
  return Boolean(
    itemId
    && currentItemIdFromData(state.pendingSongTransitionOverlayData) === itemId,
  );
}

function flushPendingSongTransitionOverlay() {
  if (!state.pendingSongTransitionOverlayData) {
    return;
  }
  const overlayItemId = currentItemIdFromData(state.pendingSongTransitionOverlayData);
  const currentItemId = currentItemIdFromData(state.data);
  if (!overlayItemId || overlayItemId !== currentItemId) {
    state.pendingSongTransitionOverlayData = null;
    state.pendingSongTransitionGeneration = 0;
    return;
  }
  const currentItem = state.data?.current_item;
  if (!selectedVideoUrlForItem(currentItem) || !selectedAudioUrlForItem(currentItem)) {
    return;
  }
  const session = state.hostPlaybackSession;
  if (!isCurrentHostPlaybackSession(session, session?.video, session?.audio)
    || session.video?.dataset?.playerItemId !== currentItemId) {
    return;
  }
  const generation = state.pendingSongTransitionGeneration;
  state.pendingSongTransitionOverlayData = null;
  state.pendingSongTransitionGeneration = 0;
  showSongTransitionOverlayForData(state.data, generation);
}

function updateLocalAdvanceDelayOverlay(session = state.hostPlaybackSession) {
  if (
    session
    && !isCurrentHostPlaybackSession(session, session.video, session.audio)
  ) {
    return false;
  }
  const overlay = ensurePlayerDelayOverlay();
  if (!overlay) {
    return;
  }
  const now = Date.now();
  const countdownStartAt = Number(state.localAdvanceDelayStartAt || 0);
  const countdownNow = countdownStartAt > 0 ? Math.max(now, countdownStartAt) : now;
  const isAudienceSurface = isPlayerPanelFullscreen() || presentationCompositionActive();
  presentationRendererApi()?.renderOverlay(overlay, presentationOverlayModel(), {
    compact: !isAudienceSurface,
    manageVisibility: false,
    now: countdownNow,
  });
  if (state.localAdvanceDelayDeadline > 0) {
    setPlayerDelayOverlayVisible(overlay);
  } else {
    hidePlayerDelayOverlay();
  }
  publishPresentationPlaybackState(session).catch(() => {});
  return true;
}

function hasLocalAdvanceDelayOverlay() {
  return Boolean(
    state.localAdvanceDelayDeadline > 0
    || state.localAdvanceDelayStartAt > 0
    || state.localAdvanceDelayTimer
    || state.localAdvanceCountdownTimer,
  );
}

function clearLocalAdvanceDelay({ resetInFlight = false, hideOverlay = true, onOverlayHidden = null } = {}) {
  if (state.localAdvanceDelayTimer) {
    window.clearTimeout(state.localAdvanceDelayTimer);
    state.localAdvanceDelayTimer = null;
  }
  if (state.localAdvanceCountdownTimer) {
    window.clearInterval(state.localAdvanceCountdownTimer);
    state.localAdvanceCountdownTimer = null;
  }
  if (hideOverlay) {
    state.localAdvanceDelayStartAt = 0;
    state.localAdvanceDelayDeadline = 0;
    state.localAdvanceOverlayDurationMs = 0;
    state.localAdvanceOverlayPrimaryItem = null;
    state.localAdvanceOverlayFollowItems = null;
    state.localAdvanceOverlayTotalCount = null;
    state.localAdvanceDelayItemId = "";
    state.manualTransitionHoldItemId = "";
    state.manualTransitionHoldGeneration = 0;
    hidePlayerDelayOverlay({ onHidden: onOverlayHidden });
  }
  state.localAdvanceDelayToken += 1;
  if (resetInFlight) {
    state.localAdvanceInFlight = false;
  }
}

function teardownMountedPlayer({ preserveAdvanceDelayOverlay = false } = {}) {
  return retireHostPlaybackSession(state.hostPlaybackSession, {
    preserveAdvanceDelayOverlay,
  });
}

function activeLocalPlayerElements() {
  const session = state.hostPlaybackSession;
  if (!isCurrentHostPlaybackSession(session, session?.video, session?.audio)) {
    return { video: null, audio: null };
  }
  return {
    video: session.video,
    audio: session.audio,
  };
}

function activePrimaryVideoElement() {
  return state.nativeOutputPreview?.video() || mountedLocalVideoElement();
}

function isActiveSplitPlayer(video, audio) {
  return !networkOutputOwnsPlayback() && isCurrentHostPlaybackSession(state.hostPlaybackSession, video, audio);
}

function isSplitPlayerSeekSettling(video, audio) {
  const session = state.hostPlaybackSession;
  return Boolean(
    session?.seekSettling
    && isCurrentHostPlaybackSession(session, video, audio),
  );
}

function captureLocalPlayerPreferences() {
  const { video, audio } = activeLocalPlayerElements();
  const primaryVideo = video || activePrimaryVideoElement();
  // Renderer observations never replace Rust/user volume intent. In particular,
  // WebKit can change element volume asynchronously after accepting a write.
  if (
    primaryVideo
    && !state.hostPlaybackSession?.seekSettling
    && !shouldHoldCurrentItemForTransition(state.data?.current_item)
  ) {
    state.localShouldBePlaying = audio ? !audio.paused || state.localShouldBePlaying : !primaryVideo.paused;
  }
}

function applyStoredVolumeToSplitPlayer(video, audio) {
  if (!video || !audio) {
    return;
  }
  if (video.bilikaraNative) {
    syncNativePlaybackSettings();
    return;
  }
  // The video carries the native controls; only the selected audio is amplified.
  video.bilikaraVolume = state.localPlayerVolume;
  video.volume = Math.min(1, state.localPlayerVolume);
  // Record the value actually exposed by the engine. iOS may ignore the write
  // and continue reporting 1 even though the audio gain correctly applies .4.
  video.bilikaraAppliedNativeVolume = Number(video.volume);
  video.muted = state.localPlayerMuted;
  applyMediaVolume(audio);
}

function syncSplitPlayerVolumeFromVideo(video, audio) {
  if (!video || !audio) {
    return;
  }
  // Observation only. Tick, mount and native events must not create commands.
  // Explicit native-control intent is admitted separately with session checks.
  recordPlaybackTrace("volume-observed", "native-observed");

}

function handleNativePlayerVolumeChange(session, video, audio) {
    if (!isCurrentHostPlaybackSession(session, video, audio)) return;
    syncSplitPlayerVolumeFromVideo(video, audio);
    // iOS provides no reliable element-volume intent source for this split
    // renderer. System output volume remains separate; its events are observed.
    if (document.documentElement.dataset.hostPlatform === "ios" || !video.controls) return;
    const nextVolume = Number(video.volume);
    const volumeChanged = Number.isFinite(nextVolume)
      && Math.abs(nextVolume - Number(video.bilikaraAppliedNativeVolume)) > .001;
    const mutedChanged = Boolean(video.muted) !== state.localPlayerMuted;
    if (!volumeChanged && !mutedChanged) return;
    video.bilikaraAppliedNativeVolume = nextVolume;
    void setLocalPlayerVolumeAndMuted(volumeChanged ? nextVolume : state.localPlayerVolume,
      Boolean(video.muted), {volumeIntent: volumeChanged, origin: "native-observed"}).catch(() => {});
}

function syncSplitSeekAudioTarget(video, audio) {
  if (!video || !audio || audio.readyState < 1) {
    return 0;
  }
  const targetAudioTime = clampMediaTime(audio, Number(video.currentTime || 0) - currentAvOffsetSeconds());
  setMediaCurrentTime(audio, targetAudioTime);
  return targetAudioTime;
}

function positionSplitPlayerForSeek(video, audio, targetTime) {
  if (Number.isFinite(targetTime)) {
    seekVideoForNavigation(video, targetTime);
  }
  syncSplitSeekAudioTarget(video, audio);
}

function scheduleSplitPlayerSeekSettle(video, audio) {
  const session = state.hostPlaybackSession;
  if (
    !isActiveSplitPlayer(video, audio)
    || !session.seekSettling
  ) {
    return;
  }
  if (session.seekSettleTimer) {
    window.clearTimeout(session.seekSettleTimer);
    session.seekSettleTimer = null;
  }
  let seekSettleTimer = null;
  seekSettleTimer = window.setTimeout(() => {
    if (
      session.seekSettleTimer !== seekSettleTimer
      || !isActiveSplitPlayer(video, audio)
    ) {
      return;
    }
    session.seekSettleTimer = null;
    settleSplitPlayerSeek(video, audio);
  }, localPlayerSeekSettlePollMs);
  session.seekSettleTimer = seekSettleTimer;
}

function beginSplitPlayerSeek(video, audio, options = {}) {
  const session = state.hostPlaybackSession;
  if (
    !video
    || !audio
    || !isActiveSplitPlayer(video, audio)
    || (!session.readyCommitted && !options.allowUncommitted)
  ) {
    return false;
  }
  if (video.bilikaraNative) {
    return beginNativePlayerSeek(session, options);
  }

  session.avOffsetAlignment = false;
  audio.bilikaraPitch?.reset();
  clearLocalPlayerSeekState(session);

  if (session.readyCommitted && ["starting", "start-retry-wait"].includes(session.phase)) {
    // This seek deliberately pauses the pair, which can reject an outstanding
    // play(). Retire that attempt BEFORE pausing so its AbortError cannot fail
    // the current seek or a later resume. The settled seek owns the next start.
    state.localPlaybackStartGeneration = Number(state.localPlaybackStartGeneration || 0) + 1;
    clearSplitPlaybackStartupWatchdog(session);
    if (session.webkitRetryTimer) {
      window.clearTimeout(session.webkitRetryTimer);
      session.webkitRetryTimer = null;
    }
    state.localPlaybackStartPromisesSettled = false;
    state.localWebKitStartRetryDone = false;
    setHostPlaybackSessionPhase(session, "ready-paused");
  }

  const resumeAfterSeek = Boolean(
    options.resumeAfterSeek
    && !shouldHoldCurrentItemForTransition(video.dataset.playerItemId),
  );
  session.seekSettling = true;
  session.seekResumeAfterSettle = resumeAfterSeek;
  session.seekSettleStartedAt = Date.now();
  session.seekResumePending = resumeAfterSeek;
  session.seekUpdatesLogicalIntent = options.updateIntent !== false;
  session.presentationFeedbackSeekTarget = session.seekUpdatesLogicalIntent
    && options.presentationFeedback !== false && Number.isFinite(options.targetTime)
    ? options.targetTime : null;
  if (session.seekUpdatesLogicalIntent) {
    session.logicalPlayIntent = resumeAfterSeek;
    state.localShouldBePlaying = resumeAfterSeek;
  }
  if (typeof options.onSettled === "function") {
    session.seekSettleCallback = options.onSettled;
  }

  if (!audio.paused) {
    audio.pause();
  }
  if (!video.paused) {
    video.bilikaraOwnedPause = true;
    video.dataset.bilikaraInternalPause = "true";
    video.pause();
  }
  positionSplitPlayerForSeek(video, audio, options.targetTime);
  reportSplitSyncDiagnostic(
    video.dataset.playerItemId || "",
    video,
    audio,
    options.diagnosticAction || "manual-video-seek",
  );
  scheduleSplitPlayerSeekSettle(video, audio);
  return true;
}

function targetAudioTimeFromVideo(video, audio) {
  if (!video || !audio) {
    return 0;
  }
  return clampMediaTime(audio, Number(video.currentTime || 0) - currentAvOffsetSeconds());
}

function settleSplitPlayerSeek(video, audio, force = false) {
  if (video?.bilikaraNative) return false;
  const session = state.hostPlaybackSession;
  if (
    !isActiveSplitPlayer(video, audio)
    || !session.seekSettling
  ) {
    return false;
  }

  const isWebKit = isWebKitPlaybackRuntime();
  const targetAudioTime = isWebKit
    ? targetAudioTimeFromVideo(video, audio)
    : syncSplitSeekAudioTarget(video, audio);
  const elapsedMs = Date.now() - session.seekSettleStartedAt;
  const audioNeedsData = targetAudioTime > 0 && audio.readyState < 2;
  const waitingForMedia = video.seeking || audio.seeking || video.readyState < 2 || audio.readyState < 1 || audioNeedsData;
  if (!force && waitingForMedia && elapsedMs < localPlayerSeekSettleMaxMs) {
    scheduleSplitPlayerSeekSettle(video, audio);
    return false;
  }

  if (isWebKit) {
    syncSplitSeekAudioTarget(video, audio);
  }
  const resumeAfterSettle = session.seekResumeAfterSettle;
  const updateIntent = session.seekUpdatesLogicalIntent;
  const feedbackTarget = session.presentationFeedbackSeekTarget;
  const onSettled = takeLocalPlayerSeekCompletion(session);

  if (
    updateIntent
    &&
    resumeAfterSettle
    && !shouldHoldCurrentItemForTransition(video.dataset.playerItemId)
  ) {
    session.logicalPlayIntent = true;
    state.localShouldBePlaying = true;
    if (state.localPlaybackStartState === "pending") {
      startSplitPlaybackPair(video, audio);
    } else {
      syncSplitPlayer(video, audio, currentAvOffsetSeconds(), !isWebKit);
    }
  } else if (updateIntent) {
    session.logicalPlayIntent = false;
    state.localShouldBePlaying = false;
    if (!audio.paused) {
      audio.pause();
    }
  }

  if (typeof onSettled === "function") {
    onSettled(true);
  }
  if (Number.isFinite(feedbackTarget)) {
    showPresentationOperationFeedback({ kind: "seek", value: feedbackTarget === 0 ? "0:00" : formatDurationSeconds(feedbackTarget) });
  }
  return true;
}

function mediaUrlBasename(media) {
  const source = String(media?.currentSrc || media?.src || "");
  if (!source) {
    return "";
  }
  try {
    const parsed = new URL(source, window.location.href);
    const parts = parsed.pathname.split("/").filter(Boolean);
    return decodeURIComponent(parts[parts.length - 1] || "");
  } catch {
    return "";
  }
}

function bufferedMediaEnd(media) {
  try {
    return media?.buffered?.length
      ? Number(media.buffered.end(media.buffered.length - 1))
      : null;
  } catch {
    return null;
  }
}

function splitVideoFrameStats(video) {
  try {
    const quality = video?.getVideoPlaybackQuality?.();
    return {
      dropped_video_frames: Number(quality?.droppedVideoFrames ?? video?.webkitDroppedFrameCount ?? 0),
      total_video_frames: Number(quality?.totalVideoFrames ?? video?.webkitDecodedFrameCount ?? 0),
    };
  } catch {
    return { dropped_video_frames: null, total_video_frames: null };
  }
}

function splitSyncSnapshot(video, audio, offsetSeconds, action) {
  const audioTime = Number(audio?.currentTime || 0);
  const videoTime = Number(video?.currentTime || 0);
  const targetVideoTime = clampMediaTime(video, audioTime - (audio?.bilikaraPitch?.delay() || 0) + offsetSeconds);
  const renderedAudioTime = audio?.bilikaraAudioClock?.outputTime?.() ?? audio?.bilikaraAudioClock?.time() ?? audioTime;
  return {
    audio_current_time: audioTime,
    video_current_time: videoTime,
    target_video_time: targetVideoTime,
    drift_seconds: videoTime - targetVideoTime,
    audio_clock_source: audio?.bilikaraAudioClock ? "web-audio-segment" : "media-element",
    rendered_audio_time: renderedAudioTime,
    rendered_audio_drift_seconds: videoTime - (renderedAudioTime - (audio?.bilikaraPitch?.delay() || 0) + offsetSeconds),
    effective_av_delay_seconds: offsetSeconds,
    pitch: audio?.bilikaraPitch?.snapshot() || null,
    audio_playback_rate: Number(audio?.playbackRate || 1),
    video_playback_rate: Number(video?.playbackRate || 1),
    audio_ready_state: Number(audio?.readyState || 0),
    video_ready_state: Number(video?.readyState || 0),
    audio_network_state: Number(audio?.networkState || 0),
    video_network_state: Number(video?.networkState || 0),
    audio_paused: Boolean(audio?.paused),
    video_paused: Boolean(video?.paused),
    audio_seeking: Boolean(audio?.seeking),
    video_seeking: Boolean(video?.seeking),
    audio_ended: Boolean(audio?.ended),
    video_ended: Boolean(video?.ended),
    audio_buffered_end: bufferedMediaEnd(audio),
    video_buffered_end: bufferedMediaEnd(video),
    synchronization_action: action,
    playback_start_state: state.localPlaybackStartState,
    local_should_be_playing: state.localShouldBePlaying,
    local_audio_playback_blocked: state.localAudioPlaybackBlocked,
    local_video_playback_blocked: state.localVideoPlaybackBlocked,
    local_video_held_for_audio: state.localVideoHeldForAudio,
    local_video_deferred_recovery: state.localVideoDeferredRecovery,
    is_webkit_runtime: isWebKitPlaybackRuntime(),
    is_tauri_runtime: Boolean(window.__TAURI__),
    is_tauri_webkit_runtime: isTauriWebKitRuntime(),
    pause_reason: action === "transition-hold"
      ? "transition-hold"
      : action === "wait-for-audio" || action === "wait-for-video" || action === "defer-video-recovery"
        ? "media-starvation"
        : state.localShouldBePlaying
          ? "internal"
          : "user-or-transition",
    transition_generation: state.manualTransitionHoldGeneration,
    pending_transition_item_id: currentItemIdFromData(state.pendingSongTransitionOverlayData),
    transition_hold_item_id: state.manualTransitionHoldItemId,
    active_delay_deadline: state.localAdvanceDelayDeadline,
    ...splitVideoFrameStats(video),
  };
}

// Opt-in, memory-only and bounded. Deliberately project numeric/enum facts:
// no media URLs, identifiers, exception text or filesystem paths enter this trace.
function recordPlaybackTrace(event, origin = "renderer") {
  const now = Date.now();
  if ((globalThis.BILIKARA_PLAYBACK_TRACE !== true && !(state.avDelayTraceUntil > now))
    || !/^[a-z0-9:-]{1,64}$/.test(event)) return;
  if (event === "av-delay-recovery") {
    if (now - (state.avDelayTraceLastSample || 0) < 250) return;
    state.avDelayTraceLastSample = now;
  }
  const session = state.hostPlaybackSession;
  const audio = session?.audio, video = session?.video;
  const finite = value => value != null && Number.isFinite(Number(value)) ? Number(value) : null;
  const pitch = audio?.bilikaraPitch?.snapshot?.();
  const frames = video?.getVideoPlaybackQuality?.();
  const entry = {
    event, origin: ["ui", "remote", "auto", "native-observed", "renderer"].includes(origin) ? origin : "renderer",
    at: Date.now(), command_seq: Number(state.volumeSaveSeq || 0),
    playback_generation: Number(session?.playbackGeneration || 0),
    attempt: Number(state.localPlaybackStartGeneration || 0),
    requested_volume: finite(state.localPlayerVolume), committed_volume: finite(state.data?.player_settings?.volume_percent),
    element_volume: finite(video?.volume), muted: Boolean(state.localPlayerMuted),
    gain_target: finite(audio?.bilikaraVolumeGain?.bilikaraTarget), gain_actual: finite(audio?.bilikaraVolumeGain?.gain.value),
    holding: Boolean(audio?.bilikaraAudioClock?.holding),
    offset_ms: finite(state.data?.player_settings?.av_offset_ms),
    video_time: finite(video?.currentTime), audio_time: finite(audio?.currentTime),
    output_time: finite(audio?.bilikaraAudioClock?.outputTime?.() ?? audio?.bilikaraAudioClock?.time()), context_time: finite(state.audioContext?.currentTime),
    context_running: state.audioContext?.state === "running", ready: Boolean(session?.readyCommitted),
    video_paused: Boolean(video?.paused), audio_paused: Boolean(audio?.paused),
    logical_play_intent: session?.logicalPlayIntent === true,
    should_play: state.localShouldBePlaying === true,
    audio_pending: Boolean(audio?.bilikaraAudioClock?.pending),
    audio_resume_wanted: Boolean(audio?.bilikaraAudioClock?.resumeWanted),
    audio_needs_reposition: Boolean(audio?.bilikaraAudioClock?.needsReposition),
    audio_ready_state: finite(audio?.readyState), video_ready_state: finite(video?.readyState),
    audio_seeking: Boolean(audio?.seeking), video_seeking: Boolean(video?.seeking),
    audio_ended: Boolean(audio?.ended), video_ended: Boolean(video?.ended),
    context_state: ["running","suspended","interrupted","closed"].includes(state.audioContext?.state) ? state.audioContext.state : "none",
    pitch_phase: ["bypass","active","priming","starting","unavailable","idle","failed"].includes(pitch?.state) ? pitch.state : "other",
    key_shift: finite(pitch?.applied),
    av_delay_sequence: finite(state.avDelayTraceSequence), previous_offset_ms: finite(state.avDelayTracePreviousOffset),
    av_delay_aligning: Boolean(session?.avOffsetAlignment), requested_rate: finite(state.localPlayerRequestedRate),
    output_alignment_delay_seconds: finite(audio?.bilikaraOutputDelay?.seconds()),
    decoded_frames: finite(frames?.totalVideoFrames), dropped_frames: finite(frames?.droppedVideoFrames),
  };
  if (!state.playbackTrace) state.playbackTrace = [];
  state.playbackTrace.push(entry);
  if (state.playbackTrace.length > 256) state.playbackTrace.splice(0, state.playbackTrace.length - 256);
}

function reportMediaDiagnostic(
  itemId,
  mediaKind,
  media,
  eventName,
  video = null,
  audio = null,
  action = "none",
  playRejection = null,
  syncDecision = null,
) {
  if (
    !media
    || !video
    || !audio
    || !isActiveSplitPlayer(video, audio)
    || (media !== video && media !== audio)
  ) {
    return false;
  }
  const mediaError = media.error;
  recordPlaybackTrace(eventName);
  const payload = {
    event: eventName,
    item_id: String(itemId || ""),
    media_kind: mediaKind,
    current_time: Number.isFinite(media.currentTime) ? Number(media.currentTime) : null,
    duration: Number.isFinite(media.duration) ? Number(media.duration) : null,
    ready_state: Number(media.readyState || 0),
    network_state: Number(media.networkState || 0),
    paused: Boolean(media.paused),
    seeking: Boolean(media.seeking),
    ended: Boolean(media.ended),
    playback_rate: Number(media.playbackRate || 1),
    buffered_end: bufferedMediaEnd(media),
    error_code: mediaError ? Number(mediaError.code || 0) : null,
    error_message: playRejection
      ? `${String(playRejection.name || "Error")}: ${String(playRejection.message || "")}`
      : mediaError
        ? String(mediaError.message || "")
        : "",
    play_rejection_name: playRejection ? String(playRejection.name || "Error") : "",
    url_basename: mediaUrlBasename(media),
    ...(video && audio ? splitSyncSnapshot(video, audio, currentAvOffsetSeconds(), action) : {}),
    ...syncDecision,
  };
  console.info("[player-media]", payload);
  apiPost("/api/player/diagnostic", payload).catch(() => {});
  return true;
}

function reportSplitStartupDiagnostic(itemId, video, audio, eventName) {
  reportMediaDiagnostic(itemId, "split", audio, eventName, video, audio, eventName);
}

function reportSplitSyncDiagnostic(itemId, video, audio, action, force = false, syncDecision = null) {
  if (!isActiveSplitPlayer(video, audio)) {
    return false;
  }
  const now = Date.now();
  if (state.avDelayTraceUntil > now) recordPlaybackTrace("av-delay-recovery");
  if (
    !force
    && now - state.localPlayerSyncLastDiagnosticAt < localPlayerSyncDiagnosticThrottleMs
  ) {
    return false;
  }
  state.localPlayerSyncLastAction = action;
  state.localPlayerSyncLastDiagnosticAt = now;
  reportMediaDiagnostic(itemId, "split", audio, `sync-${action}`, video, audio, action, null, syncDecision);
  return true;
}

function attachSplitPlayerDiagnostics(itemId, video, audio) {
  const eventNames = ["loadedmetadata", "canplay", "waiting", "stalled", "suspend", "error", "ended"];
  eventNames.forEach((eventName) => {
    addMountedPlayerListener(video, eventName, () => {
      reportMediaDiagnostic(itemId, "video", video, eventName, video, audio);
    });
    addMountedPlayerListener(audio, eventName, () => {
      reportMediaDiagnostic(itemId, "audio", audio, eventName, video, audio);
    });
  });
}

async function handleSplitVideoEnded(currentItem, video, audio, reportStatus) {
  if (
    !isActiveSplitPlayer(video, audio)
    || !state.hostPlaybackSession?.readyCommitted
  ) {
    return false;
  }
  reportStatus();
  if (!splitAudioOutputEnded(audio)) {
    state.localVideoDeferredRecovery = true;
    reportSplitSyncDiagnostic(currentItem.id, video, audio, "defer-video-recovery", true);
    return false;
  }
  return handleSplitAudioEnded(currentItem, video, audio, reportStatus);
}

function splitAudioOutputEnded(audio) {
  return Boolean(audio.ended || audio.bilikaraAudioClock?.isOutputComplete?.());
}

async function handleSplitAudioEnded(currentItem, video, audio, reportStatus) {
  if (
    state.localPlaybackEndHandled
    || !state.localShouldBePlaying
    || state.hostPlaybackSession?.logicalPlayIntent === false
    || !isActiveSplitPlayer(video, audio)
    || !state.hostPlaybackSession?.readyCommitted
  ) {
    return;
  }
  const endingSession = state.hostPlaybackSession;
  if (endingSession.pitchDraining) return;
  endingSession.pitchDraining = true;
  if (audio.bilikaraAudioClock && !await audio.bilikaraAudioClock.drain()) {
    endingSession.pitchDraining = false;
    return;
  }
  if (audio.bilikaraPitch && !await audio.bilikaraPitch.drain()) {
    endingSession.pitchDraining = false;
    return;
  }
  if (audio.bilikaraOutputDelay && !await audio.bilikaraOutputDelay.drain()) {
    endingSession.pitchDraining = false;
    return;
  }
  endingSession.pitchDraining = false;
  if (!isActiveSplitPlayer(video, audio) || state.localPlaybackEndHandled || !splitAudioOutputEnded(audio)
    || !state.localShouldBePlaying || endingSession.logicalPlayIntent === false
    || shouldHoldCurrentItemForTransition(currentItem)) return;
  state.localPlaybackEndHandled = true;
  endingSession.mediaBackend?.observe(endingSession.mediaBackend.program, { type: "eos", drained: true });
  state.localShouldBePlaying = false;
  state.hostPlaybackSession.seekResumePending = false;
  if (!video.paused) {
    video.bilikaraOwnedPause = true;
    video.dataset.bilikaraInternalPause = "true";
    video.pause();
  }
  reportStatus();
  await handleLocalPlaybackEnded("media-ended", endingSession);
  return true;
}

function holdVideoForAudio(video) {
  state.localVideoHeldForAudio = true;
  if (!video.paused) {
    video.bilikaraOwnedPause = true;
    video.dataset.bilikaraInternalPause = "true";
    video.pause();
  }
}

function scheduleSplitAudioClockRecovery(video, audio) {
  const session = state.hostPlaybackSession;
  if (session.audioClockRecoveryFrame != null) {
    return;
  }
  // The normal 120 ms tick is too coarse to release a held video in sync.
  // Use frame cadence only while catching up, never a fixed audio delay.
  const frame = window.requestAnimationFrame(() => {
    if (
      session.audioClockRecoveryFrame !== frame
      || !isCurrentHostPlaybackSession(session, video, audio)
    ) {
      return;
    }
    session.audioClockRecoveryFrame = null;
    syncSplitPlayer(video, audio, currentAvOffsetSeconds(), false);
  });
  session.audioClockRecoveryFrame = frame;
}

function splitPlaybackStartOverlay() {
  return elements.playerFrame?.querySelector(".split-playback-start-overlay") || null;
}

function splitPlaybackPairCanStartAutomatically(video, audio) {
  if (!video || !audio) {
    return false;
  }
  const minimumReadyState = isWebKitPlaybackRuntime() ? 1 : 2;
  return video.readyState >= minimumReadyState && audio.readyState >= minimumReadyState;
}

function applyInitialHostPlaybackIntent(session, video, audio) {
  if (
    state.hostPlaybackSession !== session
    || !isActiveSplitPlayer(video, audio)
    || !session.readyCommitted
    || session.phase !== "ready-paused"
    || session.initialIntentApplied
    || shouldHoldCurrentItemForTransition(video.dataset.playerItemId)
  ) {
    return false;
  }
  session.initialIntentApplied = true;
  state.localShouldBePlaying = Boolean(session.logicalPlayIntent);
  if (session.logicalPlayIntent) {
    return startSplitPlaybackPair(video, audio);
  }
  reportSplitStartupDiagnostic(
    video.dataset.playerItemId || "",
    video,
    audio,
    "startup-ready-no-play-intent",
  );
  setHostPlaybackSessionPhase(session, "paused");
  syncTauriMediaSessionState(video, { forcePosition: true });
  publishPresentationPlaybackState(session).catch(() => {});
  return true;
}

function commitHostPlaybackSessionReadyPaused(session, video, audio, { applyIntent = true } = {}) {
  if (
    state.hostPlaybackSession !== session
    || !isActiveSplitPlayer(video, audio)
    || session.readyCommitted
    || session.phase !== "binding"
    || session.seekSettling
    || !splitPlaybackPairCanStartAutomatically(video, audio)
  ) {
    return false;
  }
  if (session.pausedReadinessRecovery) {
    session.pausedReadinessRecovery = false;
    if (session.logicalPlayIntent || state.localShouldBePlaying) {
      // Play was requested while the gesture-free paused recovery restored its
      // position: start only through the existing gesture path.
      session.failureStage = "media-readiness";
      clearLocalPlayerSyncTimer(session);
      setHostPlaybackSessionPhase(session, "failed");
      updateSplitPlaybackStartOverlay(video, audio);
      return false;
    }
  }
  if (!audio.paused) {
    audio.pause();
  }
  if (!video.paused) {
    video.bilikaraOwnedPause = true;
    video.dataset.bilikaraInternalPause = "true";
    video.pause();
  }
  session.readyCommitted = true;
  session.mediaBackend?.observe(session.mediaBackend.program, { type: "ready" });
  session.readyCommitCount += 1;
  setHostPlaybackSessionPhase(session, "ready-paused");
  clearSplitPlaybackStartupWatchdog(session);
  syncTauriMediaSessionState(video, { forcePosition: true });
  publishPresentationPlaybackState(session).catch(() => {});
  if (applyIntent) applyInitialHostPlaybackIntent(session, video, audio);
  if (Number(state.data?.player_control_command?.seq) > Number(state.lastAppliedPlayerControlSeq || 0)) {
    applyRemotePlayerControl(state.data.player_control_command, state.data.current_item,
      frontendPlaybackMode(state.data.playback_mode));
  }
  return true;
}

function failHostPlaybackCandidate(session, video, audio, diagnosticAction) {
  if (
    state.hostPlaybackSession !== session
    || !isActiveSplitPlayer(video, audio)
    || session.readyCommitted
    || session.phase !== "binding"
  ) {
    return false;
  }
  session.failureStage = "media-readiness";
  // A Remote return keeps its position for the late readiness that resumes it.
  if (!session.heldForReturn) session.playbackRestore = null;
  clearLocalPlayerSeekState(session);
  clearLocalPlayerSyncTimer(session);
  return failSplitPlaybackStartup(video, audio, "media-readiness", {
    diagnosticAction,
  });
}

function isRecoverableSplitPlaybackStartState(startState = state.localPlaybackStartState) {
  return startState === "pending"
    || startState === "starting"
    || startState === "needs-user-gesture"
    || startState === "startup-failed";
}

function splitPlaybackPairNeedsStart(video, audio) {
  return Boolean(
    video
    && audio
    && isActiveSplitPlayer(video, audio)
    && isRecoverableSplitPlaybackStartState()
    && (video.paused || audio.paused
      || (audio.bilikaraPitchSource && ["suspended", "interrupted"].includes(state.audioContext?.state))),
  );
}

function updateSplitPlaybackStartOverlay(video, audio) {
  const overlay = splitPlaybackStartOverlay();
  if (!overlay) {
    return;
  }
  const button = overlay.querySelector(".split-playback-start-button");
  const needsManualRecovery = state.localPlaybackStartState === "needs-user-gesture"
    || state.localPlaybackStartState === "startup-failed"
    || (state.hostPlaybackSession?.foregroundRecovery && audio?.bilikaraPitchSource
      && ["suspended", "interrupted"].includes(state.audioContext?.state));
  overlay.classList.toggle("hidden", !needsManualRecovery);
  overlay.setAttribute("aria-hidden", String(!needsManualRecovery));
  if (button) {
    button.disabled = false;
    button.textContent = t("player.startPlayback");
    button.removeAttribute("aria-busy");
  }
}

function scheduleSplitPlaybackStartupWatchdog(video, audio) {
  const session = state.hostPlaybackSession;
  if (!isActiveSplitPlayer(video, audio)) {
    return false;
  }
  clearSplitPlaybackStartupWatchdog(session);
  if (
    !video
    || !audio
    || !isActiveSplitPlayer(video, audio)
    || !session.ownershipClaimed
    || !session.loadingStarted
    || !["binding", "starting", "start-retry-wait"].includes(session.phase)
  ) {
    return false;
  }

  const watchdogGeneration = state.localPlaybackStartGeneration;
  const watchdogItemId = String(video.dataset.playerItemId || "");
  let watchdogTimer = null;
  watchdogTimer = window.setTimeout(() => {
    if (session.startupWatchdogTimer !== watchdogTimer) {
      return;
    }
    session.startupWatchdogTimer = null;
    if (
      !isActiveSplitPlayer(video, audio)
      || state.localPlaybackStartGeneration !== watchdogGeneration
      || String(video.dataset.playerItemId || "") !== watchdogItemId
      || !["binding", "starting", "start-retry-wait"].includes(session.phase)
    ) {
      return;
    }

    let diagnosticAction = "startup-timeout-before-play-attempt";
    if (session.phase === "starting" || session.phase === "start-retry-wait") {
      if (!state.localPlaybackStartPromisesSettled) {
        diagnosticAction = "startup-play-promise-timeout";
      } else if (video.paused || audio.paused) {
        diagnosticAction = "resolved-but-still-paused";
      } else {
        diagnosticAction = "startup-timeout-after-play-resolution";
      }
    }
    if (session.phase === "binding") {
      failHostPlaybackCandidate(session, video, audio, diagnosticAction);
    } else {
      failSplitPlaybackStartup(video, audio, "startup-timeout", { diagnosticAction });
    }
  }, splitPlaybackStartupWatchdogMs);
  session.startupWatchdogTimer = watchdogTimer;
  return true;
}

function setSplitPlaybackStartState(nextState, video, audio) {
  const session = state.hostPlaybackSession;
  if (!isActiveSplitPlayer(video, audio)) {
    return false;
  }
  if (nextState === "pending") {
    setHostPlaybackSessionPhase(
      session,
      session.readyCommitted ? "ready-paused" : "binding",
    );
  } else if (nextState === "starting") {
    setHostPlaybackSessionPhase(session, "starting");
  } else if (nextState === "established") {
    const capturedOutputPlaying = audio.bilikaraAudioClock?.isOutputRunning?.()
      && (audio.ended || state.localVideoHeldForAudio);
    setHostPlaybackSessionPhase(
      session,
      (video.paused || audio.paused) && !capturedOutputPlaying ? "paused" : "playing",
    );
  } else if (nextState === "needs-user-gesture") {
    setHostPlaybackSessionPhase(session, "needs-user-gesture");
  } else if (nextState === "startup-failed") {
    setHostPlaybackSessionPhase(session, "failed");
  } else {
    return false;
  }
  if (nextState === "pending" || nextState === "starting") {
    state.localPlaybackStartPromisesSettled = false;
    scheduleSplitPlaybackStartupWatchdog(video, audio);
  } else {
    clearSplitPlaybackStartupWatchdog(session);
  }
  updateSplitPlaybackStartOverlay(video, audio);
  return true;
}

function isPlaybackPolicyRejection(error) {
  return String(error?.name || "") === "NotAllowedError";
}

function requestSplitPlaybackStart(
  video,
  audio,
  { source = "", userGesture = false } = {},
) {
  if(holdLocalPlaybackForNetworkOutput())return false;
  // The native engine has no separate start transaction; callers fall back to
  // the ordinary intent path.
  if (video?.bilikaraNative) return false;
  if (window.BilikaraAndroidPlayback?.blockStart()) return true;
  if (userGesture && isActiveSplitPlayer(video, audio)) {
    if (!video.paused && !audio.paused && resumeForegroundAudioOutput(video, audio, {renew: true})) {
      state.hostPlaybackSession.logicalPlayIntent = true;
      state.localShouldBePlaying = true;
      return true;
    }
    // Preserve the gesture's permission even while decoder readiness/seek
    // settlement prevents the normal pair-start transaction from running yet.
    resumeAudioContextBestEffort();
    const session = state.hostPlaybackSession;
    if (!session.retryReadiness?.() && session.heldForReturn
      && session.phase === "failed" && session.failureStage === "media-readiness") {
      return true;
    }
  }
  if (
    !splitPlaybackPairNeedsStart(video, audio)
    || shouldHoldCurrentItemForTransition(video.dataset.playerItemId)
  ) {
    return false;
  }

  const itemId = video.dataset.playerItemId || "";
  if (source) {
    reportSplitStartupDiagnostic(itemId, video, audio, source);
  }

  const heldSession = state.hostPlaybackSession;
  if (!userGesture && heldSession?.heldForReturn && !heldSession.readyCommitted
    && heldSession.phase === "failed" && heldSession.failureStage === "media-readiness") {
    // A returning Host whose readiness failed while held paused: a Remote play
    // records the intent, but starts only through the existing gesture path.
    heldSession.logicalPlayIntent = true;
    state.localShouldBePlaying = false;
    updateSplitPlaybackStartOverlay(video, audio);
    syncTauriMediaSessionState(video, { forcePosition: true });
    return true;
  }

  if (state.localPlaybackStartState === "needs-user-gesture" && !userGesture) {
    state.hostPlaybackSession.logicalPlayIntent = true;
    state.localShouldBePlaying = false;
    updateSplitPlaybackStartOverlay(video, audio);
    syncTauriMediaSessionState(video, { forcePosition: true });
    return true;
  }

  state.hostPlaybackSession.logicalPlayIntent = true;
  if (userGesture) state.hostPlaybackSession.presentationFeedbackPlayPending = true;
  state.localShouldBePlaying = true;
  if (state.localPlaybackStartState === "starting" && !userGesture) {
    syncTauriMediaSessionState(video, { forcePosition: true });
    return true;
  }

  state.localWebKitStartRetryDone = false;
  setSplitPlaybackStartState("pending", video, audio);
  startSplitPlaybackPair(video, audio, { userGesture });
  syncTauriMediaSessionState(video, { forcePosition: true });
  return true;
}

function requestSplitPlaybackStartFromUserGesture(video, audio, source = "user-start-intent") {
  return requestSplitPlaybackStart(video, audio, { source, userGesture: true });
}

function canRetryHostPlaybackReadiness(session = state.hostPlaybackSession) {
  const video = session?.video, audio = session?.audio;
  return Boolean(video && audio && !session.readyCommitted
    && session.phase === "failed" && session.failureStage === "media-readiness"
    && session.ownershipClaimed && session.loadingStarted && !video.error && !audio.error
    && isCurrentHostPlaybackSession(session, video, audio)
    && !video.seeking && !audio.seeking && !session.seekSettling
    && splitPlaybackPairCanStartAutomatically(video, audio));
}

function requireSplitPlaybackUserGesture(video, audio, action) {
  if (!video || !audio || !isActiveSplitPlayer(video, audio)) {
    return false;
  }
  const newlyRequired = state.localPlaybackStartState !== "needs-user-gesture";
  state.localWebKitStartRetryDone = false;
  state.localShouldBePlaying = false;
  setSplitPlaybackStartState("needs-user-gesture", video, audio);
  reportSplitStartupDiagnostic(
    video.dataset.playerItemId || "",
    video,
    audio,
    action,
  );
  if (!audio.paused) {
    audio.pause();
  }
  if (!video.paused) {
    video.bilikaraOwnedPause = true;
    video.dataset.bilikaraInternalPause = "true";
    video.pause();
  }
  if (newlyRequired) {
    reportSplitSyncDiagnostic(video.dataset.playerItemId || "", video, audio, action, true);
    if (action !== "user-start-required") {
      reportSplitSyncDiagnostic(
        video.dataset.playerItemId || "",
        video,
        audio,
        "user-start-required",
        true,
      );
    }
  }
  syncTauriMediaSessionState(video, { forcePosition: true });
  return true;
}

function setSplitPlaybackIntent(
  video,
  audio,
  shouldPlay,
  {
    source = "",
    synchronizeStartupPlayer = null,
    userGesture = false,
  } = {},
) {
  if(holdLocalPlaybackForNetworkOutput())return false;
  const session = state.hostPlaybackSession;
  if (!video || !audio || !isActiveSplitPlayer(video, audio)) {
    return false;
  }
  if (video.bilikaraNative) {
    return setNativePlaybackIntent(session, shouldPlay, { source, userGesture });
  }
  if (shouldPlay && userGesture) session?.retryReadiness?.();
  if (window.BilikaraAndroidPlayback?.interceptIntent(shouldPlay, source)) return true;

  const itemId = video.dataset.playerItemId || "";
  const nextIntent = Boolean(shouldPlay);
  const changedIntent = session.logicalPlayIntent !== nextIntent;
  session.logicalPlayIntent = nextIntent;
  if (nextIntent && video.paused) video.bilikaraOwnedPause = true;
  if (!nextIntent) {
    session.presentationFeedbackPlayPending = false;
    audio.bilikaraPitch?.reset();
    clearSplitAudioClockRecovery(session);
  }
  if (!session.readyCommitted) {
    state.localShouldBePlaying = shouldHoldCurrentItemForTransition(itemId)
      ? false
      : nextIntent;
    session.seekResumeAfterSettle = false;
    session.seekResumePending = false;
    if (!audio.paused) {
      audio.pause();
    }
    if (!video.paused) {
      video.bilikaraOwnedPause = true;
      video.dataset.bilikaraInternalPause = "true";
      video.pause();
    }
    if (source) {
      reportSplitStartupDiagnostic(itemId, video, audio, source);
    }
    return true;
  }
  if (shouldHoldCurrentItemForTransition(itemId)) {
    state.localShouldBePlaying = false;
    session.seekResumeAfterSettle = false;
    session.seekResumePending = false;
    if (!audio.paused) {
      audio.pause();
    }
    if (!video.paused) {
      video.bilikaraOwnedPause = true;
      video.dataset.bilikaraInternalPause = "true";
      video.pause();
    }
    if (source) {
      reportSplitStartupDiagnostic(itemId, video, audio, `${source}-transition-hold`);
    }
    syncTauriMediaSessionState(video, { forcePosition: true });
    return true;
  }

  state.localShouldBePlaying = nextIntent;
  if (changedIntent) session.presentationFeedbackPlayPending = nextIntent;
  if (source) {
    reportSplitStartupDiagnostic(itemId, video, audio, source);
  }

  if (!nextIntent) {
    session.seekResumeAfterSettle = false;
    session.seekResumePending = false;
    audio.bilikaraAudioClock?.stop();
    if (!audio.paused) {
      audio.pause();
    }
    if (!video.paused) {
      video.bilikaraOwnedPause = true;
      video.dataset.bilikaraInternalPause = "true";
      video.pause();
    }
    setHostPlaybackSessionPhase(session, "paused");
    clearSplitPlaybackStartupWatchdog(session);
    syncTauriMediaSessionState(video, { forcePosition: true });
    if (changedIntent) showPresentationOperationFeedback({ kind: "pause", value: "" });
    return true;
  }

  if (isSplitPlayerSeekSettling(video, audio)) {
    session.seekResumeAfterSettle = true;
    session.seekResumePending = true;
    if (!audio.paused) {
      audio.pause();
    }
    if (!video.paused) {
      video.bilikaraOwnedPause = true;
      video.dataset.bilikaraInternalPause = "true";
      video.pause();
    }
    syncTauriMediaSessionState(video, { forcePosition: true });
    return true;
  }

  if (state.localPlaybackStartState === "needs-user-gesture" && !userGesture) {
    syncTauriMediaSessionState(video, { forcePosition: true });
    return true;
  }

  if (session.phase === "paused" || session.phase === "ready-paused") {
    setHostPlaybackSessionPhase(session, "ready-paused");
    startSplitPlaybackPair(video, audio, { userGesture });
  } else if (state.localPlaybackStartState !== "established") {
    if (state.localPlaybackStartState !== "starting") {
      if (typeof synchronizeStartupPlayer === "function") {
        synchronizeStartupPlayer();
      } else {
        startSplitPlaybackPair(video, audio, { userGesture });
      }
    }
  } else {
    syncSplitPlayer(video, audio, currentAvOffsetSeconds(), false);
  }
  syncTauriMediaSessionState(video, { forcePosition: true });
  return true;
}

function tauriWebKitMediaSession() {
  if (!isTauriWebKitRuntime()) {
    return null;
  }
  const mediaSession = window.navigator?.mediaSession;
  return mediaSession && typeof mediaSession.setActionHandler === "function"
    ? mediaSession
    : null;
}

function clearTauriMediaSessionState() {
  const mediaSession = tauriWebKitMediaSession();
  if (!mediaSession) {
    return;
  }
  try {
    mediaSession.playbackState = "none";
  } catch {
    // Ignore incomplete Media Session implementations.
  }
  if (typeof mediaSession.setPositionState === "function") {
    try {
      mediaSession.setPositionState({});
    } catch {
      // Ignore incomplete Media Session implementations.
    }
  }
  state.lastTauriMediaSessionPositionAt = 0;
}

function syncTauriMediaSessionState(video, { forcePosition = false } = {}) {
  const mediaSession = tauriWebKitMediaSession();
  const { video: activeVideo, audio } = activeLocalPlayerElements();
  if (!mediaSession || !video || video !== activeVideo || !audio) {
    return false;
  }
  if (!state.hostPlaybackSession?.readyCommitted) {
    clearTauriMediaSessionState();
    return false;
  }

  try {
    mediaSession.playbackState = hostPlaybackSessionObservedPlaying(
      state.hostPlaybackSession,
      video,
      audio,
    ) ? "playing" : "paused";
  } catch {
    // Ignore incomplete Media Session implementations.
  }

  if (typeof mediaSession.setPositionState !== "function") {
    return true;
  }
  const now = Date.now();
  if (
    !forcePosition
    && now - Number(state.lastTauriMediaSessionPositionAt || 0)
      < tauriMediaSessionPositionUpdateMs
  ) {
    return true;
  }

  const duration = Number(video.duration);
  if (!Number.isFinite(duration) || duration <= 0) {
    return true;
  }
  const currentTime = Number(video.currentTime || 0);
  const position = Math.max(0, Math.min(Number.isFinite(currentTime) ? currentTime : 0, duration));
  const requestedRate = Number(video.playbackRate || 1);
  const playbackRate = Number.isFinite(requestedRate) && requestedRate > 0 ? requestedRate : 1;
  try {
    mediaSession.setPositionState({ duration, position, playbackRate });
    state.lastTauriMediaSessionPositionAt = now;
  } catch {
    // Ignore incomplete Media Session implementations.
  }
  return true;
}

function tauriMediaSessionActionEvent(action) {
  return {
    play: "media-session-play",
    pause: "media-session-pause",
    seekbackward: "media-session-seek-backward",
    seekforward: "media-session-seek-forward",
    seekto: "media-session-seek-to",
    nexttrack: "media-session-next-track",
  }[action] || "media-session-unsupported";
}

function handleTauriMediaSessionAction(action, details = {}) {
  if(networkOutputOwnsPlayback())return false;
  const mediaSession = tauriWebKitMediaSession();
  if (!mediaSession) {
    return false;
  }
  const { video, audio } = activeLocalPlayerElements();
  const playbackSession = state.hostPlaybackSession;
  if (!video || !audio) {
    clearTauriMediaSessionState();
    return false;
  }

  const eventName = tauriMediaSessionActionEvent(action);
  reportSplitStartupDiagnostic(video.dataset.playerItemId || "", video, audio, eventName);
  if (action === "play") {
    setSplitPlaybackIntent(video, audio, true, { userGesture: true });
  } else if (action === "pause") {
    setSplitPlaybackIntent(video, audio, false);
  } else if (action === "seekbackward" || action === "seekforward" || action === "seekto") {
    const resumeAfterSeek = state.localShouldBePlaying;
    const duration = Number(video.duration);
    const currentTime = Number(video.currentTime || 0);
    let targetTime = currentTime;
    if (action === "seekto") {
      targetTime = Number(details.seekTime);
    } else {
      const requestedOffset = Number(details.seekOffset);
      const offset = Number.isFinite(requestedOffset) && requestedOffset > 0
        ? requestedOffset
        : 10;
      targetTime += action === "seekbackward" ? -offset : offset;
    }
    if (!Number.isFinite(targetTime)) {
      return false;
    }
    const clampedTarget = Math.max(
      0,
      Number.isFinite(duration) && duration > 0 ? Math.min(targetTime, duration) : targetTime,
    );
    beginSplitPlayerSeek(video, audio, {
      resumeAfterSeek,
      targetTime: clampedTarget,
      diagnosticAction: eventName,
      onSettled: (applied) => {
        if (applied) {
          reportPlayerStatus(
            video.dataset.playerItemId || "",
            video,
            playbackSession,
          );
        }
      },
    });
  } else if (action === "nexttrack") {
    requestNextTrack().catch(() => {});
  } else {
    return false;
  }

  syncTauriMediaSessionState(video, { forcePosition: true });
  return true;
}

function ensureTauriMediaSessionHandlers() {
  const mediaSession = tauriWebKitMediaSession();
  if (!mediaSession || state.tauriMediaSessionOwner === mediaSession) {
    return Boolean(mediaSession);
  }
  ["play", "pause", "seekbackward", "seekforward", "seekto", "nexttrack"].forEach((action) => {
    try {
      mediaSession.setActionHandler(action, (details) => {
        handleTauriMediaSessionAction(action, details || {});
      });
    } catch {
      // Unsupported actions must not prevent the remaining handlers.
    }
  });
  state.tauriMediaSessionOwner = mediaSession;
  return true;
}

function invokeMediaPlay(media, { internalVideo = false } = {}) {
  if(networkOutputOwnsPlayback())return Promise.resolve();
  if (media.bilikaraAudioClock && !media.bilikaraAudioClock.preparePlay()) {
    return Promise.reject(new Error("Captured audio output unavailable"));
  }
  if (internalVideo) {
    media.dataset.bilikaraInternalPlay = "true";
  }
  try {
    const result = media.bilikaraAudioClock
      ? media.bilikaraAudioClock.playPrepared(() => media.play())
      : media.play();
    if (internalVideo && !media.paused) media.bilikaraOwnedPause = false;
    return Promise.resolve(result);
  } catch (error) {
    return Promise.reject(error);
  }
}

function pauseSplitPlaybackForStartupRecovery(video, audio) {
  if (!audio.paused) {
    audio.pause();
  }
  if (!video.paused) {
    video.bilikaraOwnedPause = true;
    video.dataset.bilikaraInternalPause = "true";
    video.pause();
  }
}

function failSplitPlaybackStartup(
  video,
  audio,
  prefix,
  { diagnosticAction = `${prefix}-retry-exhausted` } = {},
) {
  if (!isActiveSplitPlayer(video, audio)) {
    return false;
  }
  pauseSplitPlaybackForStartupRecovery(video, audio);
  state.localWebKitStartRetryDone = false;
  state.localShouldBePlaying = false;
  setSplitPlaybackStartState("startup-failed", video, audio);
  reportSplitStartupDiagnostic(
    video.dataset.playerItemId || "",
    video,
    audio,
    diagnosticAction,
  );
  reportSplitStartupDiagnostic(
    video.dataset.playerItemId || "",
    video,
    audio,
    "startup-failed",
  );
  reportSplitSyncDiagnostic(
    video.dataset.playerItemId || "",
    video,
    audio,
    "startup-failed",
    true,
  );
  syncTauriMediaSessionState(video, { forcePosition: true });
  return true;
}

function scheduleWebKitSplitPlaybackRetry(video, audio, { userGesture, prefix }) {
  const session = state.hostPlaybackSession;
  if (!isActiveSplitPlayer(video, audio)) {
    return false;
  }
  pauseSplitPlaybackForStartupRecovery(video, audio);
  setHostPlaybackSessionPhase(session, "start-retry-wait");
  state.localPlaybackStartPromisesSettled = false;
  scheduleSplitPlaybackStartupWatchdog(video, audio);
  reportSplitStartupDiagnostic(
    video.dataset.playerItemId || "",
    video,
    audio,
    `${prefix}-retry-scheduled`,
  );

  let retryStarted = false;
  const retryWhenReady = () => {
    if (
      retryStarted
      || !isActiveSplitPlayer(video, audio)
      || session.phase !== "start-retry-wait"
      || !state.localShouldBePlaying
      || isSplitPlayerSeekSettling(video, audio)
      || video.seeking
      || audio.seeking
      || video.readyState < 2
      || audio.readyState < 2
    ) {
      return false;
    }
    retryStarted = true;
    if (session.webkitRetryTimer) {
      window.clearTimeout(session.webkitRetryTimer);
      session.webkitRetryTimer = null;
    }
    reportSplitStartupDiagnostic(
      video.dataset.playerItemId || "",
      video,
      audio,
      `${prefix}-retry-attempt`,
    );
    startSplitPlaybackPair(video, audio, { userGesture });
    return true;
  };

  [video, audio].forEach((media) => {
    ["canplay", "seeked"].forEach((eventName) => {
      addMountedPlayerListener(media, eventName, retryWhenReady);
    });
  });
  let webkitRetryTimer = null;
  webkitRetryTimer = window.setTimeout(() => {
    if (session.webkitRetryTimer !== webkitRetryTimer) {
      return;
    }
    session.webkitRetryTimer = null;
    retryWhenReady();
  }, 50);
  session.webkitRetryTimer = webkitRetryTimer;
  return true;
}

function startSplitPlaybackPair(video, audio, { userGesture = false } = {}) {
  if (video?.bilikaraNative) {
    // Native start is an ordinary play intent for the bound program.
    return isActiveSplitPlayer(video, audio)
      && setNativePlaybackIntent(state.hostPlaybackSession, true, { source: "native-start", userGesture });
  }
  if (window.BilikaraAndroidPlayback?.blockStart()) return false;
  const session = state.hostPlaybackSession;
  if (
    !video
    || !audio
    || !isActiveSplitPlayer(video, audio)
    || !session?.readyCommitted
    || ![
      "ready-paused",
      "start-retry-wait",
      "needs-user-gesture",
      "failed",
    ].includes(session.phase)
    || (session.phase === "failed" && !userGesture)
    || shouldHoldCurrentItemForTransition(video.dataset.playerItemId)
    || isSplitPlayerSeekSettling(video, audio)
    || video.seeking
    || audio.seeking
  ) {
    return false;
  }
  if (
    !userGesture
    && (!state.localShouldBePlaying || !splitPlaybackPairCanStartAutomatically(video, audio))
  ) {
    updateSplitPlaybackStartOverlay(video, audio);
    return false;
  }
  if (state.localPlaybackStartState === "starting") {
    return false;
  }

  // The readiness retry has committed this exact program. Seek before either
  // play() in the same click stack, so neither decoder starts from zero and
  // waiting for seeked does not spend the Host's user activation.
  const restore = session.playbackRestore;
  let returnSeekPending = false;
  if (userGesture && session.heldForReturn && restore?.remoteReturn) {
    const program = session.playbackProgram;
    if (restore.itemId === program.item_id && restore.itemIncarnationId === program.item_incarnation_id
      && restore.variantId === program.selected_audio_variant_id) {
      const target = clampMediaTime(video, restore.currentTime);
      positionSplitPlayerForSeek(video, audio, target);
      if (Math.abs(video.currentTime - target) > localPlayerForceSyncEpsilonSeconds) {
        failSplitPlaybackStartup(video, audio, "restore", {diagnosticAction: "restore-seek-could-not-start"});
        return false;
      }
      returnSeekPending = video.seeking || audio.seeking;
    }
    session.playbackRestore = null;
  }

  state.localShouldBePlaying = true;
  session.logicalPlayIntent = true;
  state.localAudioPlaybackBlocked = false;
  state.localVideoPlaybackBlocked = false;
  state.localPlaybackStartGeneration = Number(state.localPlaybackStartGeneration || 0) + 1;
  const attemptGeneration = state.localPlaybackStartGeneration;
  setSplitPlaybackStartState("starting", video, audio);
  applyStoredVolumeToSplitPlayer(video, audio);
  const targetAudioTime = clampMediaTime(
    audio,
    Number(video.currentTime || 0) - currentAvOffsetSeconds(),
  );
  setMediaCurrentTime(audio, targetAudioTime);
  resumeAudioContextBestEffort();
  session.startupProgressProbe = {
    generation: attemptGeneration,
    returnSeekPending,
    videoTime: Number(video.currentTime),
    audioTime: Number(audio.currentTime),
    frames: Number(video.getVideoPlaybackQuality?.()?.totalVideoFrames ?? video.webkitDecodedFrameCount ?? 0),
  };

  reportSplitStartupDiagnostic(
    video.dataset.playerItemId || "",
    video,
    audio,
    userGesture ? "user-start-attempt" : "autoplay-attempt",
  );

  // Keep these calls adjacent and before any await/Promise callback. WebKit
  // must see both media starts in the same application-owned click stack.
  const videoPlay = invokeMediaPlay(video, { internalVideo: true });
  const audioPlay = invokeMediaPlay(audio);
  const attemptState = state.localPlaybackStartState;

  if (isWebKitPlaybackRuntime()) {
    let policyRejectionHandled = false;
    const prefix = userGesture ? "user-start" : "autoplay";
    const reportPlayRejection = (mediaKind, media, error) => {
      const action = `${prefix}-${mediaKind}-play-rejected`;
      reportMediaDiagnostic(
        video.dataset.playerItemId || "",
        mediaKind,
        media,
        action,
        video,
        audio,
        action,
        error,
      );
    };
    const handleRejection = (mediaKind, error) => {
      if (
        !isActiveSplitPlayer(video, audio)
        || state.localPlaybackStartState !== attemptState
        || state.localPlaybackStartGeneration !== attemptGeneration
        || policyRejectionHandled
      ) {
        return;
      }
      if (isPlaybackPolicyRejection(error)) {
        policyRejectionHandled = true;
        delete video.dataset.bilikaraInternalPlay;
        requireSplitPlaybackUserGesture(
          video,
          audio,
          `${prefix}-${mediaKind}-blocked`,
        );
      }
    };

    const reportPlayResolution = (mediaKind) => {
      if (
        isActiveSplitPlayer(video, audio)
        && state.localPlaybackStartState === attemptState
        && state.localPlaybackStartGeneration === attemptGeneration
      ) {
        reportSplitStartupDiagnostic(
          video.dataset.playerItemId || "",
          video,
          audio,
          `${prefix}-${mediaKind}-play-resolved`,
        );
      }
    };

    videoPlay.then(
      () => reportPlayResolution("video"),
      (error) => {
        reportPlayRejection("video", video, error);
        handleRejection("video", error);
      },
    );
    audioPlay.then(
      () => reportPlayResolution("audio"),
      (error) => {
        reportPlayRejection("audio", audio, error);
        handleRejection("audio", error);
      },
    );

    Promise.all([
      videoPlay.then(
        () => ({ mediaKind: "video", error: null }),
        (error) => ({ mediaKind: "video", error }),
      ),
      audioPlay.then(
        () => ({ mediaKind: "audio", error: null }),
        (error) => ({ mediaKind: "audio", error }),
      ),
    ]).then((results) => {
      if (
        !isActiveSplitPlayer(video, audio)
        || state.localPlaybackStartState !== attemptState
        || state.localPlaybackStartGeneration !== attemptGeneration
        || policyRejectionHandled
      ) {
        return;
      }
      state.localPlaybackStartPromisesSettled = true;
      const failed = results.filter((result) => result.error);
      if (failed.length) {
        delete video.dataset.bilikaraInternalPlay;
        const policyFailure = failed.find((result) => isPlaybackPolicyRejection(result.error));
        if (policyFailure) {
          handleRejection(policyFailure.mediaKind, policyFailure.error);
          return;
        }

        const firstFailure = failed[0];
        reportSplitSyncDiagnostic(
          video.dataset.playerItemId || "",
          video,
          audio,
          `${prefix}-${firstFailure.mediaKind}-aborted`,
        );

        // A seek-owned video pause rejects its play() with AbortError. If
        // captured output is already running, restarting it destroys the
        // resumed tail. Keep the existing watchdog and require real video
        // progress through the synchronizer instead of replaying the audio.
        if (state.localVideoHeldForAudio && audio.bilikaraAudioClock
          && failed.every(result => result.mediaKind === "video" && result.error?.name === "AbortError")) {
          audio.bilikaraAudioClock.ready();
          if (audio.bilikaraAudioClock.isOutputRunning()) {
            reportSplitStartupDiagnostic(video.dataset.playerItemId || "", video, audio,
              `${prefix}-owned-video-abort-await-progress`);
            syncSplitPlayer(video, audio, currentAvOffsetSeconds(), false);
            return;
          }
        }

        if (!state.localWebKitStartRetryDone) {
          state.localWebKitStartRetryDone = true;
          scheduleWebKitSplitPlaybackRetry(video, audio, { userGesture, prefix });
        } else {
          reportSplitSyncDiagnostic(
            video.dataset.playerItemId || "",
            video,
            audio,
            `${prefix}-${firstFailure.mediaKind}-retry-failed`,
          );
          failSplitPlaybackStartup(video, audio, prefix);
        }
        return;
      }

      // The synchronizer deliberately holds video while captured output
      // starts. That owned hold must not trigger a destructive decoder retry.
      const capturedClock = audio.bilikaraAudioClock;
      if (capturedClock && !capturedClock.failure && state.localShouldBePlaying
        && (capturedClock.pending || capturedClock.needsReposition
          || (state.audioContext && state.audioContext.state !== "running"))) {
        // Context resume may seek/pause the decoder AFTER play() resolves.
        // That seek is owned recovery, not a failed play transaction. Keep
        // the original watchdog and require actual output/frame progress.
        capturedClock.sync();
        holdVideoForAudio(video);
        scheduleSplitAudioClockRecovery(video, audio);
        return;
      }
      const capturedOutputPlaying = audio.bilikaraAudioClock?.isOutputRunning?.()
        && (audio.ended || state.localVideoHeldForAudio);
      if ((video.paused || audio.paused) && !capturedOutputPlaying) {
        delete video.dataset.bilikaraInternalPlay;
        reportSplitStartupDiagnostic(
          video.dataset.playerItemId || "",
          video,
          audio,
          `${prefix}-resolved-but-still-paused`,
        );
        if (!state.localWebKitStartRetryDone) {
          state.localWebKitStartRetryDone = true;
          scheduleWebKitSplitPlaybackRetry(video, audio, { userGesture, prefix });
        } else {
          failSplitPlaybackStartup(video, audio, prefix, {
            diagnosticAction: "resolved-but-still-paused",
          });
        }
        return;
      }

      audio.bilikaraAudioClock?.ready();
      if (audio.bilikaraAudioClock && !audio.bilikaraAudioClock.isOutputRunning()) {
        // Both play promises resolved, but output may still await context/seek.
        // Keep the bounded startup watchdog and let reconciliation prepare it.
        reportSplitStartupDiagnostic(video.dataset.playerItemId || "", video, audio, "startup-await-output");
        return;
      }
      delete video.dataset.bilikaraInternalPlay;
      setSplitPlaybackStartState("established", video, audio);
      state.localShouldBePlaying = true;
      syncTauriMediaSessionState(video, { forcePosition: true });
      if (state.localWebKitStartRetryDone) {
        reportSplitStartupDiagnostic(
          video.dataset.playerItemId || "",
          video,
          audio,
          `${prefix}-retry-success`,
        );
      }
      reportSplitStartupDiagnostic(
        video.dataset.playerItemId || "",
        video,
        audio,
        userGesture ? "user-start-success" : "autoplay-success",
      );
      reportSplitSyncDiagnostic(
        video.dataset.playerItemId || "",
        video,
        audio,
        userGesture ? "user-start-success" : "autoplay-success",
        true,
      );
      syncSplitPlayer(video, audio, currentAvOffsetSeconds(), true);
    });
    return true;
  }

  Promise.all([
    videoPlay.then(
      () => ({ mediaKind: "video", error: null }),
      (error) => ({ mediaKind: "video", error }),
    ),
    audioPlay.then(
      () => ({ mediaKind: "audio", error: null }),
      (error) => ({ mediaKind: "audio", error }),
    ),
  ]).then((results) => {
    if (
      !isActiveSplitPlayer(video, audio)
      || state.localPlaybackStartState !== attemptState
      || state.localPlaybackStartGeneration !== attemptGeneration
    ) {
      return;
    }
    state.localPlaybackStartPromisesSettled = true;
    const failed = results.filter((result) => result.error);
    if (failed.length) {
      delete video.dataset.bilikaraInternalPlay;
      const policyFailure = failed.find((result) => isPlaybackPolicyRejection(result.error));
      const prefix = userGesture ? "user-start" : "autoplay";
      if (policyFailure) {
        requireSplitPlaybackUserGesture(
          video,
          audio,
          `${prefix}-${policyFailure.mediaKind}-blocked`,
        );
      } else {
        const failure = failed[0];
        reportSplitSyncDiagnostic(
          video.dataset.playerItemId || "",
          video,
          audio,
          `${prefix}-${failure.mediaKind}-failed`,
          true,
        );
        failSplitPlaybackStartup(video, audio, prefix, {
          diagnosticAction: `${prefix}-${failure.mediaKind}-failed`,
        });
      }
      return;
    }
    if (video.paused || audio.paused) {
      failSplitPlaybackStartup(video, audio, userGesture ? "user-start" : "autoplay", {
        diagnosticAction: "resolved-but-still-paused",
      });
      return;
    }
    delete video.dataset.bilikaraInternalPlay;
    setSplitPlaybackStartState("established", video, audio);
    state.localShouldBePlaying = true;
    syncTauriMediaSessionState(video, { forcePosition: true });
    reportSplitStartupDiagnostic(
      video.dataset.playerItemId || "",
      video,
      audio,
      userGesture ? "user-start-success" : "autoplay-success",
    );
    reportSplitSyncDiagnostic(
      video.dataset.playerItemId || "",
      video,
      audio,
      userGesture ? "user-start-success" : "autoplay-success",
      true,
    );
    syncSplitPlayer(video, audio, currentAvOffsetSeconds(), true);
  });
  return true;
}

function createSplitPlaybackStartOverlay(video, audio) {
  const overlay = document.createElement("div");
  overlay.className = "split-playback-start-overlay hidden";
  overlay.setAttribute("aria-hidden", "true");
  const button = document.createElement("button");
  button.type = "button";
  button.className = "split-playback-start-button";
  button.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    requestSplitPlaybackStartFromUserGesture(video, audio, "overlay-start-intent");
  });
  overlay.appendChild(button);
  elements.playerFrame.appendChild(overlay);
  updateSplitPlaybackStartOverlay(video, audio);
  return overlay;
}

function playMediaBestEffort(
  media,
  { internalVideo = false, video = null, audio = null, mediaKind = "media" } = {},
) {
  if (window.BilikaraAndroidPlayback?.blockStart()) return false;
  const guardPendingPlay = isWebKitPlaybackRuntime();
  const generation = Number(state.localPlaybackStartGeneration || 0);
  const pending = media && mediaPlayPromisesInFlight.get(media);
  if (
    !media
    || !media.paused
    || media.ended
    || (guardPendingPlay && pending && pending.generation === generation)
  ) {
    return false;
  }
  const attempt = {generation};
  if (guardPendingPlay) mediaPlayPromisesInFlight.set(media, attempt);
  invokeMediaPlay(media, { internalVideo }).then(
    () => {
      if (guardPendingPlay && mediaPlayPromisesInFlight.get(media) === attempt) {
        mediaPlayPromisesInFlight.delete(media);
      }
      if (internalVideo && state.localPlaybackStartGeneration === generation) {
        delete media.dataset.bilikaraInternalPlay;
      }
    },
    (error) => {
      if (guardPendingPlay && mediaPlayPromisesInFlight.get(media) === attempt) {
        mediaPlayPromisesInFlight.delete(media);
      }
      if (internalVideo && state.localPlaybackStartGeneration === generation) {
        delete media.dataset.bilikaraInternalPlay;
      }
      if (video && audio && (!isActiveSplitPlayer(video, audio)
        || state.localPlaybackStartGeneration !== generation)) return;
      if (video && audio && isPlaybackPolicyRejection(error)) {
        requireSplitPlaybackUserGesture(video, audio, `${mediaKind}-playback-blocked`);
      } else if (video && audio) {
        reportSplitSyncDiagnostic(
          video.dataset.playerItemId || "",
          video,
          audio,
          `${mediaKind}-playback-failed`,
        );
      }
    },
  );
  return true;
}

function seekVideoForNavigation(video, targetTime) {
  video.dataset.bilikaraInternalSeek = "true";
  const changed = setMediaCurrentTime(video, targetTime);
  if (!changed) {
    delete video.dataset.bilikaraInternalSeek;
  }
  return changed;
}

function hasSplitPlaybackStartProgress(session, video, audio) {
  const probe = session.startupProgressProbe;
  return Boolean(session.readyCommitted && state.localShouldBePlaying
    && probe?.generation === state.localPlaybackStartGeneration
    && !video.paused && (!audio.paused || audio.bilikaraAudioClock?.hasPlayingTail?.())
    && !video.seeking && !audio.seeking
    && !video.error && !audio.error && video.readyState >= 2 && audio.readyState >= 2
    && (!audio.bilikaraPitchSource || (state.audioContext?.state === "running"
      && (!audio.bilikaraAudioClock || audio.bilikaraAudioClock.isOutputRunning())))
    && Number(video.currentTime) > probe.videoTime + .02
    && Number(audio.bilikaraAudioClock?.time() ?? audio.currentTime) > probe.audioTime + .02
    && Number(video.getVideoPlaybackQuality?.()?.totalVideoFrames ?? video.webkitDecodedFrameCount ?? 0) > probe.frames + 1);
}

function syncSplitPlayer(video, audio, offsetSeconds, forceCorrection = false) {
  // One native pipeline clock keeps audio and video aligned.
  if (video?.bilikaraNative) return;
  if (window.BilikaraAndroidPlayback?.blockStart()) return "pause";
  if (!video || !audio || !isActiveSplitPlayer(video, audio)) {
    return "none";
  }
  const session = state.hostPlaybackSession;
  // Let an unowned native pause reach its queued media event. A sync tick must
  // not race that event by manufacturing an internal resume first.
  if (session.readyCommitted && session.phase === "playing" && state.localShouldBePlaying
    && video.paused && !video.bilikaraOwnedPause && !video.ended && !video.seeking
    && (!audio.paused || audio.bilikaraAudioClock?.isOutputRunning?.())
    && !session.seekSettling && !session.seekResumePending && !globalThis.document?.hidden) {
    return "await-native-pause-intent";
  }
  if (audio.bilikaraAudioClock?.isOutputComplete?.()) return "none";
  if (audio.ended) {
    // The captured input may end before its queued output. Release a video
    // held during the last seek/resume so that the final output stays visible.
    if (audio.bilikaraAudioClock?.running && !audio.bilikaraAudioClock.holding
      && state.localShouldBePlaying && !video.ended && !video.seeking
      && !shouldHoldCurrentItemForTransition(video.dataset.playerItemId)) {
      state.localVideoHeldForAudio = state.localVideoDeferredRecovery = false;
      playMediaBestEffort(video, { internalVideo: true, video, audio, mediaKind: "video" });
      // Native input EOF can precede captured output EOF. Qualify recovery
      // from advancing output and decoded frames even on this early path.
      if (state.localPlaybackStartState === "starting" && isWebKitPlaybackRuntime()
        && hasSplitPlaybackStartProgress(state.hostPlaybackSession, video, audio)) {
        state.localPlaybackStartPromisesSettled = true;
        state.localAudioPlaybackBlocked = state.localVideoPlaybackBlocked = false;
        setSplitPlaybackStartState("established", video, audio);
        reportSplitSyncDiagnostic(video.dataset.playerItemId || "", video, audio,
          "startup-output-tail-progress", true);
      }
    }
    clearSplitAudioClockRecovery();
    return "none";
  }

  syncSplitPlayerVolumeFromVideo(video, audio);
  const requestedRate = Number(state.localPlayerRequestedRate || video.playbackRate || 1) || 1;
  if (Math.abs(audio.playbackRate - requestedRate) > 0.001) {
    audio.playbackRate = requestedRate;
  }
  if (!state.localShouldBePlaying) session.avOffsetAlignment = false;
  if (Math.abs(video.playbackRate - requestedRate) > .001) video.playbackRate = requestedRate;

  const reportAction = (action, force = false, correction = null) => {
    reportSplitSyncDiagnostic(video.dataset.playerItemId || "", video, audio, action, force, {
      sync_force_correction: Boolean(forceCorrection),
      ...correction,
    });
    return action;
  };
  const isWebKit = isWebKitPlaybackRuntime();

  const isAndroid = isAndroidNativePlaybackRuntime();
  const releaseBufferedVideoHold = () => {
    if (!isWebKit || !session.readyCommitted || !state.localShouldBePlaying
      || !state.localVideoHeldForAudio || !video.paused || video.readyState < 2
      || video.seeking || audio.seeking || video.error || audio.error) return false;
    const outputRunning = audio.bilikaraAudioClock
      ? audio.bilikaraAudioClock.isOutputRunning()
      : !audio.paused && audio.readyState >= 2;
    const time = Number(video.currentTime || 0), buffered = video.buffered;
    if (!outputRunning || !buffered || !Array.from({length: buffered.length}, (_, i) => i)
      .some(i => buffered.start(i) <= time && buffered.end(i) > time + .1)) return false;
    // The same per-generation Promise guard bounds recovery. Neither this
    // attempt nor a fulfilled play() is evidence that frames have advanced.
    return playMediaBestEffort(video, {internalVideo: true, video, audio, mediaKind: "video"});
  };
  let videoAdvancing = false, audioAdvancing = false;
  if (isWebKit) {
    const sampledAt = Date.now();
    const clockAdvancing = (media, previous) => {
      if (!previous || previous.seeking || media.seeking || media.paused || media.readyState < 2) return false;
      const delta = Number(media.currentTime) - previous.time;
      const elapsed = Math.max(0, sampledAt - previous.at) / 1000;
      return delta > 0 && delta <= elapsed * requestedRate + localPlayerForceSyncEpsilonSeconds;
    };
    videoAdvancing = clockAdvancing(video, session.syncVideoClockSample);
    audioAdvancing = clockAdvancing(audio, session.syncAudioClockSample);
    session.syncVideoClockSample = { time: Number(video.currentTime), at: sampledAt, seeking: video.seeking };
    session.syncAudioClockSample = { time: Number(audio.currentTime), at: sampledAt, seeking: audio.seeking };
  }

  if (shouldHoldCurrentItemForTransition(video.dataset.playerItemId)) {
    clearSplitAudioClockRecovery();
    state.localShouldBePlaying = false;
    if (!audio.paused) {
      audio.pause();
    }
    if (!video.paused) {
      video.bilikaraOwnedPause = true;
      video.dataset.bilikaraInternalPause = "true";
      video.pause();
    }
    return reportAction("transition-hold");
  }

  if (isSplitPlayerSeekSettling(video, audio)) {
    if (!audio.paused) {
      audio.pause();
    }
    return reportAction("pause");
  }

  // play() is already queued behind both gesture-owned seeks. Pausing one
  // decoder here would abort the pair in the middle of that start attempt.
  const probe = session.startupProgressProbe;
  if (probe?.returnSeekPending && probe.generation === state.localPlaybackStartGeneration) {
    if (state.localShouldBePlaying && (video.seeking || audio.seeking)) return reportAction("startup-pending");
    probe.returnSeekPending = false;
  }
  if (video.seeking) {
    if (!audio.paused) {
      audio.pause();
    }
    return reportAction("pause");
  }
  if (audio.seeking) {
    if ((isAndroid || isWebKit) && state.localShouldBePlaying) {
      holdVideoForAudio(video);
    }
    return reportAction("wait-for-audio");
  }

  if (state.localPlaybackStartState === "needs-user-gesture") {
    return reportAction("user-start-required");
  }
  if (state.localPlaybackStartState === "startup-failed") {
    return reportAction("startup-failed");
  }
  if (isWebKit && state.localPlaybackStartState === "pending"
    && session.readyCommitted && state.localShouldBePlaying
    && video.readyState >= 2 && audio.readyState >= 2) {
    // Settling can enqueue one final audio seek. If it made the immediate
    // restart ineligible, retry only after this tick's seek/readiness guards.
    startSplitPlaybackPair(video, audio);
  }
  // Output preparation must run while the start attempt is pending too.
  // A resumed context/seek can be ready without another media canplay event.
  audio.bilikaraAudioClock?.sync();
  if (isWebKit && state.localPlaybackStartState === "starting") {
    // Seeking audio during resume may abort/hold the initial video play while
    // the audio play Promise stays pending. Release that owned hold before
    // requiring video progress; otherwise both startup gates wait on each other.
    releaseBufferedVideoHold();
  }
  if (isWebKit && state.localPlaybackStartState === "starting"
    && hasSplitPlaybackStartProgress(session, video, audio)) {
    // WebKit can keep play() pending after a seek although both decoders are
    // advancing. Actual decoded frames and clocks qualify this attempt; an
    // old promise's later rejection must not fail the established playback.
    state.localPlaybackStartPromisesSettled = true;
    state.localAudioPlaybackBlocked = state.localVideoPlaybackBlocked = false;
    setSplitPlaybackStartState("established", video, audio);
    reportAction("startup-progress-confirmed", true);
  }
  if (
    state.localPlaybackStartState === "pending"
    || state.localPlaybackStartState === "starting"
  ) {
    return reportAction("startup-pending");
  }

  if (!state.localShouldBePlaying) {
    clearSplitAudioClockRecovery();
    if (!audio.paused) {
      audio.pause();
    }
    return reportAction("pause");
  }

  // waiting can outlive its seek; stalled describes network progress, not
  // decoder starvation. Reconcile both sticky flags with live readiness: a
  // buffered video may keep playing without another canplay/playing event,
  // otherwise its old flag would keep the independent audio paused forever.
  // WebKit may keep HAVE_CURRENT_DATA after recovering without another
  // canplay/playing event. Real clock advance also retires an old waiting flag;
  // a seek jump, paused media or a stopped clock is not recovery evidence.
  if (!video.seeking && (video.readyState >= 3 || (isWebKit && videoAdvancing))) {
    state.localVideoPlaybackBlocked = false;
  }
  if (!audio.seeking && (audio.readyState >= 3 || (isWebKit && audioAdvancing))) {
    state.localAudioPlaybackBlocked = false;
  }

  const pitch = audio.bilikaraPitch;
  if (pitch?.sync({
    video, offset: offsetSeconds, rate: requestedRate,
    hold: () => holdVideoForAudio(video),
    play: () => playMediaBestEffort(audio, { video, audio, mediaKind: "audio" }),
    // A route change deliberately pauses media. Retire pending play promises
    // before that pause so their AbortError cannot fail the new prime.
    beforePrime: () => { state.localPlaybackStartGeneration += 1; },
  })) {
    scheduleSplitAudioClockRecovery(video, audio);
    return reportAction("pitch-priming");
  }
  audio.bilikaraAudioClock?.sync();
  if (audio.bilikaraAudioClock?.holding) {
    holdVideoForAudio(video);
    if (!audio.bilikaraAudioClock.failure && state.audioContext?.state === "running") {
      scheduleSplitAudioClockRecovery(video, audio);
    }
    return reportAction("wait-for-captured-audio");
  }
  const videoTime = Number(video.currentTime || 0);
  if (video.ended) {
    if (audio.readyState >= 2 && !state.localAudioPlaybackBlocked) {
      playMediaBestEffort(audio, { video, audio, mediaKind: "audio" });
    }
    return reportAction("finish-audio");
  }

  if (video.readyState < 2 || state.localVideoPlaybackBlocked) {
    // A synchronization-owned pause cannot prove recovery by clock advance.
    // WebKit may keep HAVE_CURRENT_DATA without another canplay event. When
    // that exact position has future buffered frames and output is running,
    // one generation-scoped play attempt lets the decoder resume. Keep the
    // waiting flag until readiness/actual progress independently clears it.
    releaseBufferedVideoHold();
    state.localVideoDeferredRecovery = true;
    if (!isWebKit && !audio.paused) {
      audio.pause();
    }
    return reportAction("wait-for-video");
  }

  const rawTargetAudioTime = videoTime - offsetSeconds + (audio.bilikaraPitch?.delay(requestedRate) || 0)
    + (audio.bilikaraOutputDelay?.seconds() || 0)*requestedRate;
  if (rawTargetAudioTime < 0) {
    if (!audio.paused) {
      audio.pause();
    }
    state.localVideoDeferredRecovery = false;
    state.localVideoHeldForAudio = false;
    playMediaBestEffort(video, {
      internalVideo: true,
      video,
      audio,
      mediaKind: "video",
    });
    return reportAction("start");
  }

  if (audio.readyState < 2 || state.localAudioPlaybackBlocked) {
    holdVideoForAudio(video);
    return reportAction("wait-for-audio");
  }

  const audioTime = Number(audio.bilikaraAudioClock?.time() ?? audio.currentTime ?? 0);
  const targetAudioTime = clampMediaTime(audio, rawTargetAudioTime);
  const drift = audioTime - targetAudioTime;
  const absoluteDrift = Math.abs(drift);

  if (session.avOffsetPreciseSync && audio.bilikaraOutputDelay) {
    // A ready seek and fulfilled play() still do not say when the video
    // decoder actually restarts. Close that remaining error against output,
    // without another audio seek or inheriting the 140/500ms steady deadband.
    if (drift < -localPlayerForceSyncEpsilonSeconds) {
      holdVideoForAudio(video);
    } else {
      state.localVideoHeldForAudio = state.localVideoDeferredRecovery = false;
      if (drift > localPlayerForceSyncEpsilonSeconds
        && !audio.bilikaraOutputDelay.add(drift/requestedRate)) {
        // A decoder recovered more than the short alignment buffer can hold.
        // Rebase once against the frozen reference, rather than clamp the
        // requested offset or accumulate an unbounded renderer buffer.
        resyncMountedLocalPlayerForOffsetChange(currentAvOffsetMs());
        return reportAction("av-delay-rebase", true);
      }
      playMediaBestEffort(video, {internalVideo: true, video, audio, mediaKind: "video"});
      if (!video.paused && absoluteDrift <= localPlayerForceSyncEpsilonSeconds) {
        session.avOffsetAlignment = false;
        clearSplitAudioClockRecovery(session);
        return reportAction("av-delay-aligned");
      }
    }
    playMediaBestEffort(audio, {video, audio, mediaKind: "audio"});
    session.avOffsetAlignment = true;
    scheduleSplitAudioClockRecovery(video, audio);
    return reportAction("av-delay-aligning");
  }

  if (isAndroid || isWebKit) {
    const catchUpThreshold = isWebKit
      ? session.audioClockRecovering || state.localVideoHeldForAudio
        ? localPlayerDriftToleranceSeconds
        : localPlayerModerateSyncThresholdSeconds
      : session.audioClockRecovering || state.localVideoHeldForAudio || forceCorrection
      ? localPlayerForceSyncEpsilonSeconds
      : localPlayerDriftToleranceSeconds;
    if (drift < -catchUpThreshold) {
      // Decoder readiness does not guarantee that the output clock resumed.
      // WebKit can report a completed seek while Web Audio still drains old
      // buffers. Seeking that lagging audio again restarts the interruption
      // and lets video run further ahead. Hold video until audio catches up;
      // explicit user seeks and AV-delay changes retain their own positioning.
      session.audioClockRecovering = true;
      holdVideoForAudio(video);
      playMediaBestEffort(audio, { video, audio, mediaKind: "audio" });
      if (absoluteDrift < localPlayerHardSyncThresholdSeconds) {
        scheduleSplitAudioClockRecovery(video, audio);
      }
      return reportAction("wait-for-audio-clock");
    }
    if (session.audioClockRecovering) {
      clearSplitAudioClockRecovery(session);
      state.localVideoDeferredRecovery = false;
      state.localVideoHeldForAudio = false;
      playMediaBestEffort(video, { internalVideo: true, video, audio, mediaKind: "video" });
      return reportAction("audio-clock-aligned", true);
    }
  }

  const recovering = state.localVideoDeferredRecovery || state.localVideoHeldForAudio;
  const recoveringFromWebKitVideoStarvation = isWebKit && state.localVideoDeferredRecovery;
  const now = Date.now();
  // Android recovery/playing events are not explicit user seeks. A single
  // audio packet can appear ahead while video resumes. Do not lower the
  // threshold to 15 ms or bypass cooldown: that seeks audio again, queues
  // waiting/canplay, and can feed the same recovery loop indefinitely.
  // Manual seek and AV-offset changes have their own immediate positioning.
  const seekThreshold = isAndroid
    ? localPlayerModerateSyncThresholdSeconds
    : isWebKit
      ? localPlayerHardSyncThresholdSeconds
      : forceCorrection
        ? localPlayerForceSyncEpsilonSeconds
        : recovering
          ? localPlayerDriftToleranceSeconds
          : absoluteDrift >= localPlayerHardSyncThresholdSeconds
            ? localPlayerHardSyncThresholdSeconds
            : localPlayerModerateSyncThresholdSeconds;
  const seekAllowed = (!isWebKit && !isAndroid && forceCorrection)
    || now - state.localPlayerSyncLastSeekAt >= localPlayerSyncSeekCooldownMs;
  let action = "none";
  let correction = null;
  if (!recoveringFromWebKitVideoStarvation && absoluteDrift >= seekThreshold && seekAllowed) {
    if (audio.bilikaraPitch?.phase === "active") {
      audio.bilikaraPitch.reset();
      holdVideoForAudio(video);
      audio.pause();
      state.localPlayerSyncLastSeekAt = now;
      return reportAction("pitch-reprime");
    }
    if (setMediaCurrentTime(audio, targetAudioTime)) {
      state.localPlayerSyncLastSeekAt = now;
      action = "audio-drift-correction";
      correction = {
        // Same sign as drift_seconds (video minus offset-adjusted audio).
        // The post-seek snapshot alone misleadingly reports zero drift.
        drift_before_correction_seconds: -drift,
        correction_target_audio_time: targetAudioTime,
      };
    }
  }

  state.localVideoDeferredRecovery = false;
  state.localVideoHeldForAudio = false;
  playMediaBestEffort(video, {
    internalVideo: true,
    video,
    audio,
    mediaKind: "video",
  });
  if (targetAudioTime < Number(audio.duration || Number.POSITIVE_INFINITY) - localPlayerForceSyncEpsilonSeconds) {
    playMediaBestEffort(audio, { video, audio, mediaKind: "audio" });
  }
  if (action === "none" && recovering) {
    action = "resume";
  }
  return reportAction(action, action === "audio-drift-correction", correction);
}

function syncMountedLocalPlayer(forceCorrection = false) {
  const { video, audio } = activeLocalPlayerElements();
  if (!video || !audio) {
    return;
  }
  syncSplitPlayer(video, audio, currentAvOffsetSeconds(), forceCorrection);
}

function resyncMountedLocalPlayerForOffsetChange(previousOffsetMs = null) {
  const { video, audio } = activeLocalPlayerElements();
  if (!video || !audio) {
    return;
  }
  // Desktop WebKit may still use native unity volume. Install its existing
  // captured clock/gain route before the explicit rebase; iOS already owns it.
  if (isWebKitPlaybackRuntime() && !audio.bilikaraPitchSource) {
    holdVideoForAudio(video);
    try { ensureAudioPitchSource(audio); resumeAudioContextBestEffort(); }
    catch { setAppMessage(t("player.volumeUnavailable"), true); }
  }
  audio.bilikaraOutputDelay?.reset();
  audio.bilikaraPitch?.reset();
  const shouldContinuePlaying = Boolean(
    state.localShouldBePlaying && state.hostPlaybackSession?.logicalPlayIntent !== false
    && !video.ended
    && !state.localPlaybackEndHandled
    && !shouldHoldCurrentItemForTransition(video.dataset.playerItemId),
  );
  // Freeze the reference BEFORE sampling it. Letting video advance during an
  // asynchronous audio seek adds that decoder's variable seek duration to the
  // requested offset. Ordinary drift thresholds cannot repair small changes.
  const waitingForOpening = Number(video.currentTime || 0) < currentAvOffsetSeconds();
  const alignWebKit = isWebKitPlaybackRuntime() && shouldContinuePlaying && !waitingForOpening;
  // Keep this clock relationship for the session: a later WebKit decoder hold
  // must not reintroduce a random residual just after the first aligned tick.
  if (isWebKitPlaybackRuntime()) state.hostPlaybackSession.avOffsetPreciseSync = true;
  state.hostPlaybackSession.avOffsetAlignment = alignWebKit;
  if (alignWebKit) holdVideoForAudio(video);
  const rawTargetAudioTime = Number(video.currentTime || 0) - currentAvOffsetSeconds();
  const targetAudioTime = clampMediaTime(audio, rawTargetAudioTime);
  state.avDelayTraceUntil = Date.now() + 8000;
  state.avDelayTraceSequence = (state.avDelayTraceSequence || 0) + 1;
  state.avDelayTracePreviousOffset = previousOffsetMs;
  recordPlaybackTrace("av-delay-change", "ui");
  const audioRepositioned = audio.readyState >= 1
    && setMediaCurrentTime(audio, targetAudioTime, localPlayerForceSyncEpsilonSeconds,
      shouldContinuePlaying && rawTargetAudioTime >= 0);

  if (!shouldContinuePlaying || rawTargetAudioTime < 0) {
    if (!audio.paused) {
      audio.pause();
    }
  } else if (
    state.localPlaybackStartState === "established"
    && audio.readyState >= 2
    && !state.localAudioPlaybackBlocked
  ) {
    playMediaBestEffort(audio, { video, audio, mediaKind: "audio" });
  }

  if (audioRepositioned) {
    reportSplitSyncDiagnostic(
      video.dataset.playerItemId || "",
      video,
      audio,
      "av-delay-audio-resync",
      true,
    );
  }
  if (alignWebKit) {
    // Release against the ready output on frame cadence, not the 120ms steady
    // tick. Readiness/play events below resume this work after a pending seek.
    scheduleSplitAudioClockRecovery(video, audio);
  }
  return audioRepositioned;
}

function resyncMountedLocalPlayerIfOffsetChanged(previousOffsetMs) {
  if (Number(previousOffsetMs) === currentAvOffsetMs()) {
    return false;
  }
  resyncMountedLocalPlayerForOffsetChange(previousOffsetMs);
  return true;
}

function applyStoredVolumeToSinglePlayer(video) {
  if (!video) {
    return;
  }
  applyMediaVolume(video);
}

function applyStoredVolumeToMountedPlayer() {
  const { video, audio } = activeLocalPlayerElements();
  if (video && audio) {
    applyStoredVolumeToSplitPlayer(video, audio);
    return;
  }
  applyStoredVolumeToSinglePlayer(activePrimaryVideoElement());
}

function currentHostVolumePercent() {
  const output = state.data?.media_output;
  const control = globalThis.BilikaraVolumeControl;
  const level = control?.receiverLevel(output);
  if (control?.receiverMode(output)) return state.receiverVolumeDraft?.percent ?? level?.percent ?? null;
  if (level) return level.percent;
  if (control?.networkVolumeUnavailable(output)) return null;
  return Math.round(state.localPlayerVolume * 100);
}

function currentHostMuted() {
  const output = state.data?.media_output;
  const control = globalThis.BilikaraVolumeControl;
  const level = control?.receiverLevel(output);
  if (control?.receiverMode(output)) return state.receiverVolumeDraft?.muted ?? level?.muted ?? false;
  if (control?.networkVolumeUnavailable(output)) return level?.muted ?? false;
  return state.localPlayerMuted;
}

function setRangeFillPercent(input, percent) {
  if (!input) {
    return;
  }
  const normalizedPercent = Math.max(0, Math.min(100, Number(percent || 0)));
  const nextValue = `${normalizedPercent}%`;
  if (input.style.getPropertyValue("--range-fill-percent") !== nextValue) {
    input.style.setProperty("--range-fill-percent", nextValue);
  }
}

function renderVolumeControls(playbackMode) {
  if (!elements.volumePanel || !elements.volumeSlider || !elements.volumeMuteButton || !elements.volumeValue) {
    return;
  }

  const isLocalMode = playbackMode === "local";
  const volumeControl = globalThis.BilikaraVolumeControl;
  const output = state.data?.media_output;
  const unavailable = volumeControl?.networkVolumeUnavailable(output);
  volumeControl?.refreshAutomatic(elements.volumeSlider);
  const volumePercent = currentHostVolumePercent();
  const muted = currentHostMuted();
  const muteLabel = muted ? t("player.unmute") : t("player.mute");
  const signature = JSON.stringify({
    isLocalMode,
    unavailable,
    receiver: volumeControl?.receiverMode(output),
    reconnecting: volumeControl?.receiverReconnecting(output),
    unconfirmed: output?.receiver_volume?.unconfirmed,
    volumeError: output?.volume_error,
    volumePercent,
    muteLabel,
    muted,
  });

  if (signature === state.volumeControlsRenderSignature) {
    return;
  }
  state.volumeControlsRenderSignature = signature;

  setClassToggle(elements.volumePanel, "hidden", !isLocalMode);
  if (volumeControl?.renderAvailability(elements.volumeSlider, unavailable, output)) {
    setAppMessage(t("mediaOutput.volumeReceiverFailed"), true);
  }
  volumeControl?.render(elements.volumeSlider, elements.volumeValue, volumePercent, output, t);
  elements.volumeMuteButton.querySelectorAll("[data-volume-icon]").forEach((icon) => {
    icon.classList.toggle("hidden", icon.dataset.volumeIcon !== (muted ? "muted" : "unmuted"));
  });
  elements.volumeMuteButton.setAttribute("aria-label", muteLabel);
  elements.volumeMuteButton.setAttribute("title", muteLabel);
  setClassToggle(elements.volumeMuteButton, "is-muted", muted);
}

function networkDspUnavailable() {
  const output = state.data?.media_output;
  // L1 and the composited L2 both render pitch, delay and track live.
  return output?.target === "purek" && !["L1", "L2"].includes(output.pipeline_level);
}

function renderNetworkDspHelp(panel, helpId) {
  const help = document.getElementById(helpId);
  if (!help) return;
  const unavailable = networkDspUnavailable();
  help.hidden = !unavailable;
  help.parentElement.querySelector("[data-network-dsp-default]").hidden = unavailable;
  // A refused source cannot be fixed by changing the delivery mode.
  const reason = state.data?.media_output?.pipeline_reason;
  setTextContent(help, t(reason === "long_gop" ? "mediaOutput.dspUnavailableSource" : "mediaOutput.dspUnavailable"));
  // Keep the positioned bubble associated only with its info trigger.
  // Disabled controls describe the reason itself, including while the bubble is closed.
  for (const control of panel.querySelectorAll("input,button:not(.cache-advanced-info-button)")) {
    const ids = new Set((control.getAttribute("aria-describedby") || "").split(/\s+/).filter(Boolean));
    if (unavailable) ids.add(helpId);
    else ids.delete(helpId);
    if (ids.size) control.setAttribute("aria-describedby", [...ids].join(" "));
    else control.removeAttribute("aria-describedby");
  }
}

function renderKeyShiftControls(playbackMode) {
  if (!elements.keyShiftPanel || !elements.keyShiftInput) {
    return;
  }

  const isLocalMode = playbackMode === "local";
  setClassToggle(elements.keyShiftPanel, "hidden", !isLocalMode);
  const unavailable = networkDspUnavailable();
  for (const control of elements.keyShiftPanel.querySelectorAll("input,button:not(.cache-advanced-info-button)")) {
    control.disabled = unavailable || control.getAttribute("aria-busy") === "true";
  }
  renderNetworkDspHelp(elements.keyShiftPanel, "host-key-shift-network-dsp");

  const keyShift = Number(state.pendingPlayerKeyShift?.value ?? state.data?.player_settings?.key_shift ?? 0);
  if (document.activeElement !== elements.keyShiftInput) {
    elements.keyShiftInput.value = String(keyShift);
  }

  if (elements.keyShiftResetButton) {
    elements.keyShiftResetButton.disabled = unavailable || keyShift === 0
      || elements.keyShiftResetButton.getAttribute("aria-busy") === "true";
  }
  const pitchStatus = document.getElementById("pitch-status");
  const { audio } = activeLocalPlayerElements();
  const pitch = audio?.bilikaraPitch;
  if (pitchStatus) {
    const failed = audio?.bilikaraPitchFailure || pitch?.failure;
    pitchStatus.textContent = keyShift && failed ? t("player.pitchUnavailable") : "";
    pitchStatus.hidden = !pitchStatus.textContent;
  }
  globalThis.BilikaraHostLayout?.syncPlayerFieldWidths?.();
}

async function setLocalPlayerKeyShift(keyShift) {
  const boundedKeyShift = Math.max(-6, Math.min(6, Number(keyShift || 0)));
  const requestSeq = markLocalVolumeWrite();
  state.pendingPlayerKeyShift = {value: boundedKeyShift, seq: requestSeq};

  const { audio } = activeLocalPlayerElements();
  if (audio) {
    applyKeyShiftToAudio(audio, boundedKeyShift);
  }

  renderKeyShiftControls(frontendPlaybackMode(state.data?.playback_mode));

  try {
    const nextData = await queueLocalPlayerSettingsWrite("/api/player/key-shift", { key_shift: boundedKeyShift });
    if (!nextData) return;
    const accepted = acceptHostStateSnapshot(nextData);
    if (state.pendingPlayerKeyShift?.seq === requestSeq) state.pendingPlayerKeyShift = null;
    if (requestSeq !== state.volumeSaveSeq) {
      return;
    }
    // Once this write is acknowledged, newer Remote volume/mute settings
    // must no longer be hidden by the optimistic-update suppression window.
    state.playerSettingsEchoSuppressUntil = 0;
    if (accepted) {
      syncLocalPlayerSettingsFromSnapshot(state.data?.player_settings);
    }
    if (accepted) renderPresentationFeedback();
    renderKeyShiftControls(frontendPlaybackMode(state.data?.playback_mode));
  } catch (error) {
    if (state.pendingPlayerKeyShift?.seq === requestSeq) {
      state.pendingPlayerKeyShift = null;
      if (requestSeq === state.volumeSaveSeq) state.playerSettingsEchoSuppressUntil = 0;
      const {audio} = activeLocalPlayerElements();
      if (audio) applyKeyShiftToAudio(audio);
      renderKeyShiftControls(frontendPlaybackMode(state.data?.playback_mode));
      setAppMessage(error.message, true);
    }
  }
}

async function applyKeyShiftControl(control, keyShift) {
  if (control.disabled || control.getAttribute("aria-busy") === "true") return;
  const disabled = control.disabled;
  control.disabled = true;
  control.setAttribute("aria-busy", "true");
  try {
    await setLocalPlayerKeyShift(keyShift);
  } finally {
    control.disabled = disabled;
    control.removeAttribute("aria-busy");
    renderKeyShiftControls(frontendPlaybackMode(state.data?.playback_mode));
  }
}

function disposeAudioPitchProcessor(audio) {
  audio?.bilikaraPitch?.dispose();
  if (audio) audio.bilikaraPitch = null;
}

function disconnectAudioPitchSource(audio) {
  if (!audio?.bilikaraPitchSource) {
    return;
  }
  try {
    audio.bilikaraPitchSource.disconnect();
  } catch {
    // Disconnect is idempotent across route changes and teardown.
  }
  audio.bilikaraPitchRoute = "";
}

function disposeAudioPitchShifter(audio) {
  if (!audio) {
    return;
  }
  disposeAudioPitchProcessor(audio);
  audio.bilikaraAudioClock?.dispose();
  audio.bilikaraAudioClock = null;
  disconnectAudioPitchSource(audio);
  // Retain the source identity: an element cannot be wrapped a second time.
  audio.bilikaraPitchRetired = true;
  audio.bilikaraVolumeGain?.disconnect();
  audio.bilikaraVolumeGain = null;
  audio.bilikaraOutputDelay?.dispose();
  audio.bilikaraOutputDelay = null;
}

function disposeSharedAudioContext() {
  const audioContext = state.audioContext;
  state.audioContext = null;
  if (!audioContext || audioContext.state === "closed") {
    return;
  }
  try {
    const closeResult = audioContext.close?.();
    closeResult?.catch?.(() => {});
  } catch {
    // Page and reset teardown must remain best-effort across browser implementations.
  }
}

function resumeAudioContextBestEffort() {
  const audioContext = state.audioContext;
  if (!audioContext || !["suspended", "interrupted"].includes(audioContext.state)) {
    return;
  }
  try {
    const resumeResult = audioContext.resume?.();
    resumeResult?.catch?.(() => {});
  } catch {
    // Autoplay policy and browser teardown races must not interrupt playback control.
  }
}

function ensureAudioPitchSource(audio) {
  if (audio.bilikaraPitchRetired) return null;
  if (audio.bilikaraPitchSource) {
    return audio.bilikaraPitchSource;
  }
  if (!window.AudioContext && !window.webkitAudioContext) {
    return null;
  }
  if (!state.audioContext) {
    state.audioContext = new (window.AudioContext || window.webkitAudioContext)();
  }
  const session = state.hostPlaybackSession;
  const needsClock = typeof isWebKitPlaybackRuntime === "function" && isWebKitPlaybackRuntime()
    && session?.audio === audio;
  if (needsClock && !globalThis.BilikaraAudioClock) throw new Error("Audio clock unavailable");
  const wasPlaying = !audio.paused;
  const initialTime = Number(audio.currentTime || 0);
  if (needsClock) audio.pause();

  addMountedPlayerListener(audio, "play", resumeAudioContextBestEffort);
  const gain = state.audioContext.createGain();
  gain.gain.value = state.localPlayerVolume;
  gain.bilikaraTarget = gain.gain.value;
  gain.connect(state.audioContext.destination);
  try {
    audio.bilikaraPitchSource = state.audioContext.createMediaElementSource(audio);
  } catch (error) {
    gain.disconnect();
    if (needsClock && wasPlaying) playMediaBestEffort(audio, { video: session.video, audio, mediaKind: "audio" });
    throw error;
  }
  audio.bilikaraVolumeGain = gain;
  // Once routed through Web Audio, gain owns the full level. This also avoids
  // relying on writable HTMLMediaElement.volume in mobile WebKit.
  audio.volume = 1;
  if (needsClock) audio.bilikaraOutputDelay = new BilikaraAudioClock.AlignmentDelay({
    context: state.audioContext, destination: gain,
    current: () => isCurrentHostPlaybackSession(session, session.video, audio),
  });
  audio.bilikaraPitchSource.connect(audio.bilikaraOutputDelay?.node || gain);
  audio.bilikaraPitchRoute = "direct";
  if (needsClock) {
    audio.bilikaraAudioClock = new BilikaraAudioClock.CapturedClock({
      audio, context: state.audioContext,
      current: () => isCurrentHostPlaybackSession(session, session.video, audio),
      shouldPlay: () => Boolean(session.logicalPlayIntent && state.localShouldBePlaying),
      play: () => playMediaBestEffort(audio, { video: session.video, audio, mediaKind: "audio" }),
      changed: () => applyMediaVolume(audio),
      unavailable: kind => {
        setAppMessage(t("player.volumeUnavailable"), true);
        if (kind === "context-closed") recoverAudioPitchOutput(audio, kind);
      },
    });
    audio.bilikaraAudioClock.seek(initialTime, wasPlaying);
  }
  return audio.bilikaraPitchSource;
}

function applyMediaVolume(media) {
  if (!media) return;
  if (media.bilikaraNative) {
    syncNativePlaybackSettings();
    return;
  }
  const volume = Math.max(0, Math.min(5, state.localPlayerVolume));
  // iOS does not expose a writable element volume. Reuse the existing Web
  // Audio gain route for attenuation as well as boost. WebKit iOS prepares it
  // before first playback: capturing an already-running decoder can leave a
  // silent gap in the new source. Other platforms keep their native unity path.
  const iosVolume = globalThis.document?.documentElement?.dataset?.nativeHost === "true"
    && globalThis.document.documentElement.dataset.hostPlatform === "ios";
  const prepareIOSSource = iosVolume && typeof isWebKitPlaybackRuntime === "function" && isWebKitPlaybackRuntime();
  media.bilikaraVolume = volume;
  media.volume = media.bilikaraVolumeGain ? 1 : Math.min(1, volume);
  media.muted = state.localPlayerMuted;
  if ((volume > 1 || (iosVolume && volume !== 1) || prepareIOSSource) && !media.bilikaraPitchSource && !media.bilikaraGainErrorReported) {
    try {
      if (state.pitchContextFailure === "media-clock") throw new Error("Media source clock unavailable");
      if (!ensureAudioPitchSource(media)) throw new Error("Web Audio unavailable");
      if (media.paused === false) resumeAudioContextBestEffort();
    } catch (error) {
      if (!media.bilikaraGainErrorReported) {
        media.bilikaraGainErrorReported = true;
        console.error("Failed to enable playback gain:", error);
        setAppMessage(t("player.volumeUnavailable"), true);
      }
    }
  }
  const gain = media.bilikaraVolumeGain;
  if (gain) {
    const target = media.bilikaraAudioClock && (media.bilikaraAudioClock.holding || state.localPlayerMuted) ? 0 : volume;
    if (gain.bilikaraTarget !== target) {
      if (media.bilikaraAudioClock?.holding) {
        gain.gain.cancelScheduledValues(state.audioContext.currentTime);
        gain.gain.value = 0;
      } else {
        gain.gain.setTargetAtTime(target, state.audioContext.currentTime, 0.015);
      }
      gain.bilikaraTarget = target;
    }
  }
}

function setupAudioPitchShifter(audio) {
  applyKeyShiftToAudio(audio);
}

function recoverAudioPitchOutput(audio, kind) {
  state.pitchContextFailure = kind;
  const session = state.hostPlaybackSession;
  queueMicrotask(() => {
    if (!isCurrentHostPlaybackSession(session, session?.video, audio)) return;
    const item = state.data?.current_item;
    state.pendingPlaybackRestore = {
      itemId: item.id, itemIncarnationId: item.item_incarnation_id,
      variantId: session.playbackProgram.selected_audio_variant_id,
      currentTime: Number(session.video.currentTime || 0),
      wasPlaying: Boolean(session.logicalPlayIntent),
    };
    // A captured element cannot regain native output by disconnecting its source.
    // Use the existing session restore path when its context/clock is unusable.
    if (state.audioContext?.state === "closed") state.audioContext = null;
    // Replace only the unusable media graph. Retiring its still-current native
    // program would prevent the same owner from claiming the replacement pair.
    retireHostPlaybackSession(session, {
      preserveAdvanceDelayOverlay: true,
      releaseProgramOwnership: false,
    });
    renderPlayer(item, frontendPlaybackMode(state.data?.playback_mode));
  });
}

function applyKeyShiftToAudio(audio, overrideKeyShift = null) {
  if (!audio || audio.bilikaraPitchRetired) return;
  if (audio.bilikaraNative) {
    syncNativePlaybackSettings();
    return;
  }
  const rawKeyShift = Number(overrideKeyShift ?? state.pendingPlayerKeyShift?.value ?? state.data?.player_settings?.key_shift ?? 0);
  const keyShift = Number.isFinite(rawKeyShift) ? Math.max(-6, Math.min(6, rawKeyShift)) : 0;
  if (!keyShift && !audio.bilikaraPitch) return; // native zero-shift path
  const unavailable = (kind) => {
    audio.bilikaraPitchFailure = kind;
    if (!audio.bilikaraPitchErrorReported) {
      audio.bilikaraPitchErrorReported = true;
      setAppMessage(t("player.pitchUnavailable"), true);
    }
    renderKeyShiftControls(frontendPlaybackMode(state.data?.playback_mode));
    if (kind === "context-closed" || kind === "media-clock") recoverAudioPitchOutput(audio, kind);
  };
  if (!audio.bilikaraPitch) {
    if (audio.bilikaraPitchFailure) return;
    if (state.pitchContextFailure || !globalThis.BilikaraPitch || !globalThis.isSecureContext
      || typeof WebAssembly !== "object" || typeof AudioWorkletNode !== "function") {
      unavailable("unsupported-context");
      return;
    }
    try {
      if (!state.audioContext) {
        state.audioContext = new (window.AudioContext || window.webkitAudioContext)();
      }
      const session = state.hostPlaybackSession;
      audio.bilikaraPitch = new BilikaraPitch.PlayerPitch({
        audio, context: state.audioContext,
        source: audio.bilikaraPitchSource, destination: audio.bilikaraOutputDelay?.node || audio.bilikaraVolumeGain,
        connectInput: () => {
          const source = ensureAudioPitchSource(audio);
          if (!source) throw new Error("media-source");
          return { source, destination: audio.bilikaraOutputDelay?.node || audio.bilikaraVolumeGain };
        },
        current: () => isCurrentHostPlaybackSession(session, session.video, audio),
        changed: () => renderKeyShiftControls(frontendPlaybackMode(state.data?.playback_mode)),
        unavailable,
      });
    } catch {
      unavailable("initialization");
      return;
    }
  }
  const previousShift = audio.bilikaraPitch.requested;
  audio.bilikaraPitch.setShift(keyShift);
  if (!audio.paused && previousShift !== keyShift) resumeAudioContextBestEffort();
}

function persistLocalVolumePreferences() {
  writeLocalPreference(storageKeys.playerVolume, state.localPlayerVolume);
  writeLocalPreference(storageKeys.playerMuted, state.localPlayerMuted);
}

async function setLocalPlayerVolumeAndMuted(
  nextVolume,
  nextMuted,
  { reportError = true, volumeIntent = true, origin = "ui" } = {},
) {
  const control = globalThis.BilikaraVolumeControl;
  const output = state.data?.media_output;
  if (control?.networkVolumeUnavailable(output)) return false;
  if (control?.receiverMode(output)) {
    const percent = volumeIntent ? Math.max(0, Math.min(100, Math.round(nextVolume * 100))) : currentHostVolumePercent();
    if (percent === null) return false;
    const draft = {percent, muted: Boolean(nextMuted), connection: control.receiverConnection(output)};
    state.receiverVolumeDraft = draft;
    const renderVolume = () => renderVolumeControls(frontendPlaybackMode(state.data?.playback_mode));
    renderVolume();
    try {
      const next = await queueLocalPlayerSettingsWrite("/api/player/volume", {
        ...(volumeIntent ? {volume_percent: percent} : {}),
        is_muted: draft.muted,
      });
      if (state.receiverVolumeDraft === draft) state.receiverVolumeDraft = null;
      if (next && acceptHostStateSnapshot(next)) render();
      return Boolean(next);
    } catch (error) {
      if (reportError) setAppMessage(error.message, true);
      throw error;
    } finally {
      if (state.receiverVolumeDraft === draft) state.receiverVolumeDraft = null;
      renderVolume();
    }
  }
  const normalizedVolume = Math.max(0, Math.min(5, Number(nextVolume || 0)));
  const normalizedMuted = Boolean(nextMuted);
  const previousVolume = state.localPlayerVolume;
  const previousMuted = state.localPlayerMuted;
  const requestSeq = markLocalVolumeWrite();
  state.localPlayerVolume = normalizedVolume;
  state.localPlayerMuted = normalizedMuted;
  recordPlaybackTrace("volume-command", origin);
  persistLocalVolumePreferences();
  applyStoredVolumeToMountedPlayer();
  renderVolumeControls(frontendPlaybackMode(state.data?.playback_mode));
  try {
    const nextData = await queueLocalPlayerSettingsWrite("/api/player/volume", {
      ...(volumeIntent ? { volume_percent: Math.round(normalizedVolume * 100) } : {}),
      is_muted: state.localPlayerMuted,
    });
    if (!nextData) {
      if (requestSeq === state.volumeSaveSeq) {
        syncLocalPlayerSettingsFromSnapshot(state.data?.player_settings);
        renderVolumeControls(frontendPlaybackMode(state.data?.playback_mode));
      }
      return;
    }
    const accepted = acceptHostStateSnapshot(nextData);
    if (requestSeq !== state.volumeSaveSeq) {
      return;
    }
    state.playerSettingsEchoSuppressUntil = 0;
    syncLocalPlayerSettingsFromSnapshot(state.data?.player_settings);
    if (accepted) {
      render();
    }
  } catch (error) {
    if (requestSeq !== state.volumeSaveSeq) {
      return;
    }
    state.playerSettingsEchoSuppressUntil = 0;
    state.localPlayerVolume = Number(state.data?.player_settings?.volume_percent ?? previousVolume * 100) / 100;
    state.localPlayerMuted = state.data?.player_settings?.is_muted ?? previousMuted;
    persistLocalVolumePreferences();
    applyStoredVolumeToMountedPlayer();
    renderVolumeControls(frontendPlaybackMode(state.data?.playback_mode));
    if (reportError) {
      setAppMessage(error.message, true);
    }
    throw error;
  }
}

async function setLocalPlayerVolume(nextVolume, { unmute = true } = {}) {
  const normalizedVolume = Math.max(0, Math.min(5, Number(nextVolume || 0)));
  const nextMuted = unmute && normalizedVolume > 0 ? false : currentHostMuted();
  try {
    await setLocalPlayerVolumeAndMuted(normalizedVolume, nextMuted);
  } catch {
    // The shared setter already restored the previous state and reported the error.
  }
}

async function toggleLocalPlayerMute() {
  try {
    await setLocalPlayerVolumeAndMuted(currentHostVolumePercent() / 100, !currentHostMuted(), { volumeIntent: false });
  } catch {
    // The shared setter already restored the previous state and reported the error.
  }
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

function preferredAudioVariantPopoverDirection(naturalHeight = 220) {
  const anchor = elements.audioVariantToggle?.getBoundingClientRect?.()
    || elements.audioVariantAnchor?.getBoundingClientRect?.();
  if (!anchor) {
    return "down";
  }
  const toolbarBottom = elements.topbar?.getBoundingClientRect?.().bottom || 0;
  const inset = 12;
  const gap = 8;
  const spaceBelow = Math.max(0, window.innerHeight - anchor.bottom - inset - gap);
  const spaceAbove = Math.max(0, anchor.top - Math.max(inset, toolbarBottom + 8) - gap);
  if (spaceBelow >= naturalHeight) {
    return "down";
  }
  return spaceAbove > spaceBelow ? "up" : "down";
}

function clearAudioVariantPopoverPosition() {
  const popover = elements.audioVariantPopover;
  if (!popover) return;
  for (const property of ["left", "top", "width", "maxHeight", "transformOrigin"]) {
    popover.style[property] = "";
  }
  delete popover.dataset.popoverDirection;
}

function positionAudioVariantPopover() {
  const popover = elements.audioVariantPopover;
  if (!state.audioVariantBarExpanded || !popover) return;
  const row = elements.audioVariantAnchor.getBoundingClientRect();
  const anchor = elements.audioVariantToggle.getBoundingClientRect();
  const inset = 12;
  const gap = 8;
  const topBoundary = Math.max(inset, (elements.topbar?.getBoundingClientRect().bottom || 0) + gap);
  const width = Math.min(640, window.innerWidth - inset * 2, Math.max(320, row.width));
  popover.style.width = `${width}px`;
  popover.style.maxHeight = "none";
  const naturalHeight = Math.ceil(popover.scrollHeight + 2);
  const direction = preferredAudioVariantPopoverDirection(Math.min(naturalHeight, 240));
  const availableHeight = direction === "down"
    ? window.innerHeight - anchor.bottom - inset - gap
    : anchor.top - topBoundary - gap;
  const maxHeight = Math.max(44, Math.min(naturalHeight, availableHeight, 240));
  const left = Math.max(inset, Math.min(anchor.right - width, window.innerWidth - inset - width));
  const top = direction === "down" ? anchor.bottom + gap : anchor.top - gap - maxHeight;
  state.audioVariantPopoverDirection = direction;
  popover.dataset.popoverDirection = direction;
  popover.style.left = `${left}px`;
  popover.style.top = `${Math.max(inset, Math.round(top))}px`;
  popover.style.maxHeight = `${Math.round(maxHeight)}px`;
  window.BilikaraPartSelector?.syncLabels(popover);
}

function setAudioVariantPopoverOpen(open, { restoreFocus = false } = {}) {
  const nextOpen = Boolean(open) && !elements.audioVariantBar.classList.contains("is-inline");
  const wasOpen = state.audioVariantBarExpanded;
  state.audioVariantBarExpanded = nextOpen;
  elements.audioVariantBar.classList.toggle("is-expanded", nextOpen);
  const toggle = elements.audioVariantToggle;
  toggle.classList.toggle("is-expanded", nextOpen);
  toggle.setAttribute("aria-expanded", String(nextOpen));
  toggle.setAttribute("aria-label", nextOpen ? t("player.collapseParts") : t("player.expandParts"));
  elements.audioVariantPopover.hidden = !nextOpen;
  elements.audioVariantBackdrop.hidden = !nextOpen;
  elements.audioVariantBackdrop.inert = !nextOpen;
  elements.audioVariantBackdrop.setAttribute("aria-hidden", String(!nextOpen));
  if (!nextOpen) {
    // Keep geometry through the exit animation; clearing it immediately
    // changes wrapping and panel size while the panel is still visible.
    const closing = elements.audioVariantPopover;
    const sequence = closing.__closeSequence = (closing.__closeSequence || 0) + 1;
    Promise.allSettled((closing.getAnimations?.() || []).map(animation => animation.finished)).then(() => {
      if (!state.audioVariantBarExpanded && closing.__closeSequence === sequence) clearAudioVariantPopoverPosition();
    });
    if (restoreFocus) toggle.focus({ preventScroll: true });
    return;
  }
  if (state.stageControlTrayOpen && !stageControlsAreInline()) setStageControlTrayOpen(false);
  closeCacheAdvancedInfo();
  setRemoteQrPinned(false, { dismissTransient: true });
  positionAudioVariantPopover();
  // Every opening begins with P1; resize/snapshot updates preserve the reader's position.
  if (!wasOpen) elements.audioVariantPopover.scrollTop = 0;
}

function syncAudioVariantOverflow() {
  const bar = elements.audioVariantBar;
  const popover = elements.audioVariantPopover;
  const list = bar?.querySelector(".audio-variant-list");
  if (!list || elements.audioVariantAnchor.hidden || !bar.clientWidth) return false;
  bar.classList.add("is-inline");
  elements.audioVariantToggle.classList.add("hidden");
  const buttons = [...list.children];
  buttons.forEach(button => button.classList.remove("hidden"));
  const fits = list.scrollWidth <= bar.clientWidth + 1;
  if (fits) {
    setAudioVariantPopoverOpen(false);
  } else {
    bar.classList.remove("is-inline");
    elements.audioVariantToggle.classList.remove("hidden");
    const available = list.clientWidth;
    const gap = Number.parseFloat(getComputedStyle(list).columnGap) || 0;
    const selected = buttons.find(button => button.classList.contains("active")) || buttons[0];
    let used = selected?.getBoundingClientRect().width || 0;
    for (const button of buttons) {
      if (button === selected) continue;
      const width = button.getBoundingClientRect().width;
      const show = used + gap + width <= available + 1;
      button.classList.toggle("hidden", !show);
      if (show) used += gap + width;
    }
    if (state.audioVariantBarExpanded) positionAudioVariantPopover();
  }
  window.BilikaraPartSelector?.syncLabels(bar);
  return !fits;
}

document.fonts?.ready?.then(syncAudioVariantOverflow);

function renderAudioVariantBar(currentItem, playbackMode) {
  const variants = currentItem && playbackMode === "local" ? partOptionsForItem(currentItem) : [];
  window.BilikaraPartSelector?.renderCastStatus(state.data?.media_output, variants.length > 1);
  if (playbackMode !== "local" || !currentItem) {
    const signature = JSON.stringify({ hidden: true, playbackMode, itemId: currentItem?.id || "", language: state.language });
    if (signature === state.audioVariantBarRenderSignature) {
      return;
    }
    state.audioVariantBarRenderSignature = signature;
    if (elements.audioVariantBar.childElementCount) {
      elements.audioVariantBar.replaceChildren();
    }
    elements.audioVariantPopover.replaceChildren();
    setAudioVariantPopoverOpen(false);
    setClassToggle(elements.audioVariantBar, "hidden", true);
    if (elements.audioVariantAnchor) {
      elements.audioVariantAnchor.hidden = true;
    }
    setClassToggle(elements.audioVariantToggle, "hidden", true);
    state.audioVariantBarItemId = "";
    return;
  }

  if (variants.length <= 1) {
    const signature = JSON.stringify({
      hidden: true,
      playbackMode,
      itemId: currentItem.id,
      variantCount: variants.length,
      language: state.language,
    });
    if (signature === state.audioVariantBarRenderSignature) {
      return;
    }
    state.audioVariantBarRenderSignature = signature;
    if (elements.audioVariantBar.childElementCount) {
      elements.audioVariantBar.replaceChildren();
    }
    elements.audioVariantPopover.replaceChildren();
    setAudioVariantPopoverOpen(false);
    setClassToggle(elements.audioVariantBar, "hidden", true);
    if (elements.audioVariantAnchor) {
      elements.audioVariantAnchor.hidden = true;
    }
    setClassToggle(elements.audioVariantToggle, "hidden", true);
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
    message => setAppMessage(message, true),
  );
  paintCache();

  const signature = JSON.stringify({
    hidden: false,
    itemId: currentItem.id,
    selectedVariantId: selectedVariant?.id || "",
    buttonsDisabled,
    language: state.language,
    variants: variants.map((variant) => ({
      id: variant.id,
      label: variant.label || variant.id,
      page: variant.page || "",
      bound: Boolean(variant.bound),
    })),
  });
  if (signature === state.audioVariantBarRenderSignature) {
    return;
  }
  state.audioVariantBarRenderSignature = signature;

  elements.audioVariantBar.replaceChildren();
  elements.audioVariantPopover.replaceChildren();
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
    button.append(label);
    button.title = text.textContent;
    button.dataset.itemId = currentItem.id;
    button.dataset.variantId = variant.id;
    button.dataset.page = String(variant.page || "");
    button.dataset.bound = String(Boolean(variant.bound));
    button.disabled = variant.bound ? buttonsDisabled : false;
    button.classList.toggle("active", variant.bound && variant.id === selectedVariant?.id);
    button.classList.toggle("pending-bind", !variant.bound);
    list.appendChild(button);
  });

  elements.audioVariantToggle.setAttribute(
    "aria-label",
    state.audioVariantBarExpanded ? t("player.collapseParts") : t("player.expandParts"),
  );
  elements.audioVariantToggle.setAttribute("aria-expanded", String(state.audioVariantBarExpanded));

  elements.audioVariantPopover.append(list.cloneNode(true));
  elements.audioVariantBar.append(list);
  paintCache();
  elements.audioVariantBar.classList.toggle("is-expanded", state.audioVariantBarExpanded);
  setClassToggle(elements.audioVariantBar, "hidden", false);
  if (elements.audioVariantAnchor) {
    elements.audioVariantAnchor.hidden = false;
  }

  requestAnimationFrame(() => {
    if (!elements.audioVariantBar.contains(list) && !elements.audioVariantPopover.contains(list)) {
      return;
    }
    syncAudioVariantOverflow();
    schedulePersistentStageMeasurement();
  });
}

function renderAvSyncControls(playbackMode, playerSettings) {
  if (!elements.avSyncPanel || !elements.avOffsetInput) {
    return;
  }

  const isLocalMode = playbackMode === "local";
  elements.avSyncPanel.classList.toggle("hidden", !isLocalMode);
  const offsetMs = currentAvOffsetMs();
  const delayState = playerSettings?.av_delay || {};
  const unavailable = networkDspUnavailable();
  renderNetworkDspHelp(elements.avSyncPanel, "host-av-sync-network-dsp");
  elements.avOffsetInput.disabled = unavailable || state.avOffsetSaving;
  elements.avSyncPanel.querySelectorAll("button[data-step]").forEach((button) => {
    button.disabled = unavailable || state.avOffsetSaving;
  });
  if (elements.avOffsetResetButton) {
    elements.avOffsetResetButton.disabled = unavailable || state.avOffsetSaving || !Boolean(delayState.has_local_adjustment);
  }
  if (elements.avDelayLockButton) {
    const locked = Boolean(delayState.locked);
    const hasLocal = Boolean(delayState.has_local_adjustment);
    elements.avDelayLockButton.querySelectorAll("[data-av-lock-icon]").forEach((icon) => {
      icon.classList.toggle("hidden", icon.dataset.avLockIcon !== (locked ? "locked" : "unlocked"));
    });
    elements.avDelayLockButton.disabled = unavailable || state.avOffsetSaving || !Boolean(delayState.lock_button_enabled);
    elements.avDelayLockButton.dataset.locked = String(locked);
    elements.avDelayLockButton.dataset.hasLocal = String(hasLocal);
    elements.avDelayLockButton.setAttribute("aria-pressed", String(locked));
    const labelKey = locked
      ? hasLocal ? "player.unlockAvDelayAdjusted" : "player.unlockAvDelay"
      : hasLocal ? "player.lockAvDelayAdjusted" : "player.lockAvDelay";
    elements.avDelayLockButton.dataset.i18nAriaLabel = labelKey;
    elements.avDelayLockButton.setAttribute("aria-label", t(labelKey));
    elements.avDelayLockButton.title = t(labelKey);
  }
  if (document.activeElement !== elements.avOffsetInput || state.avOffsetSaving) {
    elements.avOffsetInput.value = String(offsetMs);
  }
  globalThis.BilikaraHostLayout?.syncPlayerFieldWidths?.();
}

function createSplitPlayerStartupSynchronizer(video, audio, maybeRestorePlayback) {
  return () => {
    const session = state.hostPlaybackSession;
    if (state.hostPlaybackSession !== session || !isActiveSplitPlayer(video, audio)) {
      return false;
    }
    if (isSplitPlayerSeekSettling(video, audio)) {
      settleSplitPlayerSeek(video, audio);
      return true;
    }
    if (!session.readyCommitted && session.heldForReturn && session.logicalPlayIntent === false
      && !state.localShouldBePlaying && canRetryHostPlaybackReadiness(session)) {
      // A Remote return still holds this song paused, so its late readiness
      // needs no gesture: bind the same claimed program again, restore its
      // position and commit it paused, which reports that position to Rust.
      // A play intent keeps the existing gesture path instead.
      session.failureStage = "";
      session.pausedReadinessRecovery = true;
      setHostPlaybackSessionPhase(session, "binding");
      // The watchdog failure cleared the periodic sync; resume it as the manual retry does.
      session.startSyncTimer?.();
    }
    if (session.readyCommitted || session.phase !== "binding") {
      if (canRetryHostPlaybackReadiness(session)) renderPresentationHostSurface(session);
      return false;
    }
    if (!splitPlaybackPairCanStartAutomatically(video, audio)) {
      updateSplitPlaybackStartOverlay(video, audio);
      return true;
    }
    if (!session.restoreStarted && maybeRestorePlayback()) {
      session.restoreStarted = true;
      return true;
    }
    return commitHostPlaybackSessionReadyPaused(session, video, audio);
  };
}

function hostPlaybackMountData(currentItem, program = state.data?.playback_program) {
  return {
    videoUrl: selectedVideoUrlForItem(currentItem),
    audioUrl: selectedAudioUrlForItem(currentItem),
    mountable: Boolean(program?.artifact_set_id),
  };
}

function createHostPlaybackSession(playbackGeneration, playbackProgram) {
  return {
    playbackGeneration,
    playbackProgram,
    phase: "requested",
    video: null,
    audio: null,
    mountData: null,
    loadingStarted: false,
    readyCommitted: false,
    readyCommitCount: 0,
    statusSequence: 0,
    lastReportedStatusSignature: "",
    lastStatusHeartbeatAt: 0,
    logicalPlayIntent: true,
    initialIntentApplied: false,
    restoreStarted: false,
    failureStage: "",
    eventCleanups: [],
    syncTimer: null,
    startupTimer: null,
    startupWatchdogTimer: null,
    webkitRetryTimer: null,
    audioStarvationTimer: null,
    audioClockRecoveryFrame: null,
    audioClockRecovering: false,
    hiddenPauseTimer: null,
    frameClickTimer: null,
    seekSettling: false,
    seekResumeAfterSettle: false,
    seekSettleStartedAt: 0,
    seekSettleTimer: null,
    seekSettleCallback: null,
    seekResumePending: false,
    seekUpdatesLogicalIntent: true,
    playbackRestore: null,
    ownershipClaimStarted: false,
    ownershipClaimed: false,
    ownershipClaimFailed: false,
    ownershipClaimRequest: null,
    retirementReleaseSent: false,
  };
}

function isCurrentHostPlaybackSession(session, video, audio) {
  if (
    !session
    || state.hostPlaybackSession !== session
    || session.phase === "retiring"
    || session.phase === "retired"
    || state.data?.playback_generation !== session.playbackGeneration
    || !playbackProgramDescriptorsEqual(
      state.data?.playback_program ?? null,
      session.playbackProgram,
    )
  ) {
    return false;
  }
  if (video !== undefined && session.video !== video) {
    return false;
  }
  if (audio !== undefined && session.audio !== audio) {
    return false;
  }
  return true;
}

function retireHostPlaybackSession(
  session,
  { preserveAdvanceDelayOverlay = false, releaseProgramOwnership = true } = {},
) {
  if (
    !session
    || session.phase === "retiring"
    || session.phase === "retired"
  ) {
    return false;
  }
  const ownsCurrentSession = state.hostPlaybackSession === session;
  setHostPlaybackSessionPhase(session, "retiring");
  session.mediaBackend?.dispose();
  clearLocalPlayerEventListeners(session);
  clearWebKitAudioStarvationTimer(session);
  clearLocalPlayerSyncTimer(session);
  clearPlayerFrameClickTimer(session);
  clearLocalPlayerSeekState(session);
  session.playbackRestore = null;

  if (ownsCurrentSession) {
    state.localWebKitStartRetryDone = false;
    clearLocalPlayerControlsHideTimer();
    state.localPlayerSyncLastSeekAt = 0;
    state.localPlayerSyncLastAction = "";
    state.localPlayerSyncLastDiagnosticAt = 0;
    state.localVideoHeldForAudio = false;
    state.localVideoDeferredRecovery = false;
    state.localAudioPlaybackBlocked = false;
    state.localVideoPlaybackBlocked = false;
    state.localPlaybackStartGeneration = 0;
    state.localPlaybackStartPromisesSettled = false;
    state.localPlaybackEndHandled = false;
    clearTauriMediaSessionState();
    if (!preserveAdvanceDelayOverlay) {
      state.pendingSongTransitionOverlayData = null;
      state.pendingSongTransitionGeneration = 0;
      clearLocalAdvanceDelay({ resetInFlight: true });
    }
  }

  const retiredMedia = session.native
    ? []
    : [session.video, session.audio].filter(Boolean);
  let nativeRetirement = null;
  if (session.native) {
    const controller = session.native;
    session.native = null;
    session.nativeStage = null;
    // Settles only once the backend confirms the sink is gone; every
    // replacement (native, Legacy, network preview) waits for it.
    nativeRetirement = controller.stop().then(() => {
      if (state.localNativeRetirement === nativeRetirement) state.localNativeRetirement = null;
      return true;
    });
    state.localNativeRetirement = nativeRetirement;
    deactivateNativeVideoSurface();
  }
  retiredMedia.forEach((media) => {
    media.bilikaraInlineControls?.dispose();
    disposeAudioPitchShifter(media);
    try {
      media.pause();
    } catch {
      // Ignore pause failures during exact session retirement.
    }
    try {
      media.removeAttribute("src");
      media.load();
    } catch {
      // Detached media can finish retiring without further cleanup.
    }
  });
  session.video = null;
  session.audio = null;
  session.mountData = null;
  setHostPlaybackSessionPhase(session, "retired");
  if (state.hostPlaybackSession === session) {
    state.hostPlaybackSession = null;
  }
  if (releaseProgramOwnership) {
    // AppState may hand a released program to another client, so a native
    // sink must be confirmed retired before ownership is released.
    if (nativeRetirement) void nativeRetirement.then(() => acknowledgeRetiredHostPlaybackSession(session));
    else acknowledgeRetiredHostPlaybackSession(session);
  }
  return true;
}

function acknowledgeRetiredHostPlaybackSession(session) {
  const identity = exactHostPlaybackOwnershipIdentity(session);
  if (
    !identity
    || !session.ownershipClaimStarted
    || session.retirementReleaseSent
  ) {
    return false;
  }
  session.retirementReleaseSent = true;
  apiPost("/api/player/retire-program", identity).catch(() => {
    // A lost retirement acknowledgement fails closed on the Host server.
  });
  return true;
}

function exactHostPlaybackOwnershipIdentity(session) {
  const playbackGeneration = Number(session?.playbackGeneration);
  const itemIncarnationId = String(
    session?.playbackProgram?.item_incarnation_id || "",
  );
  const artifactSetId = String(
    session?.playbackProgram?.artifact_set_id || "",
  );
  if (
    !session
    || !Number.isSafeInteger(playbackGeneration)
    || playbackGeneration < 1
    || !itemIncarnationId
    || !artifactSetId
  ) {
    return null;
  }
  return {
    playback_generation: playbackGeneration,
    item_incarnation_id: itemIncarnationId,
    artifact_set_id: artifactSetId,
  };
}

function failHostPlaybackOwnershipClaim(session) {
  if(networkOutputOwnsPlayback()) {session.ownershipClaimStarted=false;session.ownershipClaimRequest=null;return false;}
  if (
    !isCurrentHostPlaybackSession(session, session?.video, session?.audio)
    || session.phase !== "binding"
    || session.loadingStarted
  ) {
    return false;
  }
  session.ownershipClaimFailed = true;
  session.failureStage = "artifact-ownership";
  retireHostPlaybackSession(session);
  state.hostPlaybackSession = session;
  renderPreparingHostPlaybackState(state.data?.current_item ?? null);
  return true;
}

function beginHostPlaybackSessionOwnershipClaim(session) {
  if (
    !isCurrentHostPlaybackSession(session, session?.video, session?.audio)
    || session.phase !== "binding"
    || session.loadingStarted
    || session.ownershipClaimStarted
  ) {
    return false;
  }
  const identity = exactHostPlaybackOwnershipIdentity(session);
  if (!identity) {
    failHostPlaybackOwnershipClaim(session);
    return false;
  }
  session.ownershipClaimStarted = true;
  session.ownershipClaimRequest = Promise.resolve()
    .then(() => apiPost("/api/player/claim-program", identity))
    .then(
      (result) => {
        if (result?.claimed !== true) {
          failHostPlaybackOwnershipClaim(session);
          return;
        }
        session.ownershipClaimed = true;
        if(networkOutputOwnsPlayback())return;
        if (!isCurrentHostPlaybackSession(session, session.video, session.audio)) {
          return;
        }
        if (!session.mediaBackend.load(session.mediaBackend.program)) {
          failHostPlaybackCandidate(
            session,
            session.video,
            session.audio,
            "media-loading-could-not-start",
          );
        }
      },
      () => {
        failHostPlaybackOwnershipClaim(session);
      },
    );
  return true;
}

function replaceHostPlayerView(...nodes) {
  const overlay = playerDelayOverlay();
  const download = elements.playerFrame.querySelector(".presentation-download-status");
  const announcement = elements.presentationHostAnnouncement;
  elements.playerFrame.replaceChildren(...nodes);
  if (overlay) {
    elements.playerFrame.appendChild(overlay);
  }
  if (download) elements.playerFrame.appendChild(download);
  if (announcement) {
    elements.playerFrame.appendChild(announcement);
  }
}

function renderEmptyHostPlaybackState() {
  const empty = document.createElement("div");
  empty.className = "empty-state";
  const text = document.createElement("p");
  text.textContent = t("player.empty");
  empty.appendChild(text);
  replaceHostPlayerView(empty);
}

function renderPreparingHostPlaybackState(currentItem) {
  const empty = document.createElement("div");
  empty.className = "empty-state";
  const text = document.createElement("p");
  text.textContent = t("player.preparingTracks");
  const hint = document.createElement("p");
  hint.className = "empty-hint";
  hint.textContent = hostCacheDetailTextForItem(currentItem) || t("player.cachingFallback");
  empty.append(text, hint);
  replaceHostPlayerView(empty);
}

function captureHostPlaybackRestoreForReplacement(session, nextProgram, currentItem) {
  if (
    state.pendingPlaybackRestore
    || !session
    || !session.readyCommitted
    || session.phase === "retiring"
    || session.phase === "retired"
    || state.hostPlaybackSession !== session
    || !session.video
    || !session.audio
    || !session.playbackProgram?.artifact_set_id
    || !nextProgram?.artifact_set_id
    || session.playbackProgram.item_id !== nextProgram.item_id
    || session.playbackProgram.item_incarnation_id !== nextProgram.item_incarnation_id
    || playbackProgramDescriptorsEqual(session.playbackProgram, nextProgram)
  ) {
    return;
  }
  captureLocalPlayerPreferences();
  state.pendingPlaybackRestore = {
    itemId: currentItem.id,
    itemIncarnationId: nextProgram.item_incarnation_id,
    variantId: nextProgram.selected_audio_variant_id,
    currentTime: Number(session.video.currentTime || 0),
    wasPlaying: Boolean(session.logicalPlayIntent),
  };
}

function claimPendingHostPlaybackRestore(session, currentItem) {
  const pendingRestore = state.pendingPlaybackRestore;
  if (!pendingRestore) {
    return null;
  }
  if (pendingRestore.remoteReturn) {
    // Rust continued the session and owns the current item; a restarted
    // checkpoint names it with a new incarnation. Accept only the same queue
    // item and audio variant in its accepted program, else drop the position.
    state.pendingPlaybackRestore = null;
    if (
      pendingRestore.itemId !== currentItem.id
      || session.playbackProgram?.item_id !== currentItem.id
      || session.playbackProgram?.item_incarnation_id !== currentItem.item_incarnation_id
      || pendingRestore.variantId !== session.playbackProgram?.selected_audio_variant_id
    ) {
      return null;
    }
    return {...pendingRestore, itemIncarnationId: currentItem.item_incarnation_id};
  }
  if (
    pendingRestore.itemIncarnationId !== currentItem.item_incarnation_id
    || pendingRestore.itemIncarnationId !== session.playbackProgram?.item_incarnation_id
  ) {
    state.pendingPlaybackRestore = null;
    return null;
  }
  if (
    pendingRestore.itemId !== currentItem.id
    || pendingRestore.variantId !== session.playbackProgram?.selected_audio_variant_id
  ) {
    return null;
  }
  state.pendingPlaybackRestore = null;
  return pendingRestore;
}

function mountHostPlaybackSessionElements(session, currentItem, mountData) {
  if (shouldMountNativeHostPlayback(session)) {
    return mountNativeHostPlaybackSession(session, currentItem, mountData);
  }
  const video = document.createElement("video");
  video.dataset.playerRole = "video";
  video.bilikaraOwnedPause = false;
  video.controls = false;
  video.removeAttribute("controls");
  video.setAttribute("controlsList", "nofullscreen");
  if (globalThis.document?.documentElement?.dataset?.hostPlatform === "ios") {
    globalThis.BilikaraPresentationRenderer?.keepVideoLocal?.(video, "ios", globalThis.BILIKARA_IOS_VIDEO_HANDOFF_CONTROL === true);
    video.disablePictureInPicture = true;
    video.setAttribute("disablepictureinpicture", "");
  }
  // Start the split pair together once both streams expose metadata. Waiting
  // for canplay deadlocks WebKit when the video intentionally preloads metadata.
  video.autoplay = false;
  video.playsInline = true;
  video.tabIndex = 0;
  video.preload = "metadata";
  const audio = document.createElement("audio");
  audio.dataset.playerRole = "audio";
  audio.preload = "auto";
  video.dataset.playerItemId = currentItem.id;
  session.video = video;
  session.audio = audio;
  session.mountData = mountData;
  const program = Object.freeze({ ...session.playbackProgram, playback_generation: session.playbackGeneration });
  session.mediaBackend = BilikaraMediaBackend.createLegacyPlaybackAdapter({
    program,
    current: () => isCurrentHostPlaybackSession(session, video, audio) ? program : null,
    capabilities: { independentAudio: true, pitch: true, signedAvDelay: true, output: "existing-host" },
    ports: {
      load: () => beginHostPlaybackSessionElementLoading(session),
      play: options => setSplitPlaybackIntent(video, audio, true, options),
      pause: () => setSplitPlaybackIntent(video, audio, false),
      seek: seconds => seekHostPlayer(video, audio, seconds),
      setVolume: (volume, muted, options) => setLocalPlayerVolumeAndMuted(volume, muted, options),
      setKeyShift: semitones => setLocalPlayerKeyShift(semitones),
      setAvDelay: milliseconds => setAvOffset(milliseconds),
      selectAudioVariant: variantId => selectHostAudioVariant(variantId),
      snapshot: () => ({ program, phase: session.phase, ready: session.readyCommitted,
        playing: hostPlaybackSessionObservedPlaying(session),
        timeSeconds: video.currentTime,
        audioTimeSeconds: audio.bilikaraAudioClock?.outputTime() ?? audio.currentTime,
        audioTimeBasis: audio.bilikaraAudioClock ? "output-segment" : "reported-media",
        durationSeconds: audio.duration,
        keyShift: Number(state.pendingPlayerKeyShift?.value ?? state.data?.player_settings?.key_shift ?? 0),
        avDelayMs: currentAvOffsetMs(), volume: state.localPlayerVolume, muted: state.localPlayerMuted }),
      stop: () => retireHostPlaybackSession(session),
      // Existing session retirement below owns all media/DSP/lease teardown.
    },
  });
  replaceHostPlayerView(video, audio);
  return { video, audio };
}

// ---- Local native execution ------------------------------------------------
// The engine executes the exact claimed program; AppState still decides every
// transition. A native session uses media-element shaped facades so status
// reports, presentation publication and Remote progress stay engine neutral.

function nativePlaybackModule() {
  return globalThis.BilikaraNativePlayback || null;
}

function selectedMediaEngine() {
  const status = state.mediaEngineStatus;
  if (!nativePlaybackModule()?.available() || state.mediaEngineFallback || networkOutputOwnsPlayback()) return "legacy";
  // Dual-screen output keeps the selected native engine; its picture moves to
  // the Audience window (see nativeAudienceSurfaceActive).
  if (status?.configured === "android" && status.android?.available) return "android";
  if (status?.configured === "ios" && status.ios?.available) return "ios";
  if (status?.configured === "macos" && status.macos?.available) return "macos";
  if (status?.configured === "windows" && status.windows?.available) return "windows";
  return status?.configured === "gstreamer" && status.gstreamer?.available ? "gstreamer" : "legacy";
}

function nativePlaybackEngineSelected() {
  return selectedMediaEngine() !== "legacy";
}

function activeMediaEngine(session = state.hostPlaybackSession) {
  return session?.native ? session.engine : "legacy";
}

const NATIVE_RETIREMENT_NOTICE_MS = 3000;

// A pending native retirement never fails: the native bridge keeps
// confirming it, so a delayed acknowledgement or recovered device lets the
// waiting load continue. A long wait is explained once to the user.
function awaitNativeRetirement(session, load) {
  const retirement = state.localNativeRetirement || state.nativeDocumentRetirement;
  if (!retirement) return null;
  if (!session.nativeRetirementWaiting) {
    session.nativeRetirementWaiting = true;
    const notice = window.setTimeout(() => {
      if (session.nativeRetirementWaiting && isCurrentHostPlaybackSession(session, session.video, session.audio)) {
        setAppMessage(t("playbackEngine.retirementPending"), true);
      }
    }, NATIVE_RETIREMENT_NOTICE_MS);
    retirement.then(() => {
      window.clearTimeout(notice);
      session.nativeRetirementWaiting = false;
      if (!isCurrentHostPlaybackSession(session, session.video, session.audio)) return;
      load(session);
    });
  }
  return true;
}

async function hydrateMediaEngineStatus() {
  const native = nativePlaybackModule();
  if (!native?.available()) {
    state.mediaEngineStatus = null;
    renderMediaEngineSettings();
    return null;
  }
  const status = await Promise.race([
    native.status(),
    new Promise(resolve => window.setTimeout(() => resolve(null), 3000)),
  ]);
  state.mediaEngineStatus = status && typeof status === "object" ? status : null;
  renderMediaEngineSettings();
  return state.mediaEngineStatus;
}

function nativeKeyShift() {
  const raw = Number(state.pendingPlayerKeyShift?.value ?? state.data?.player_settings?.key_shift ?? 0);
  return Number.isFinite(raw) ? Math.max(-6, Math.min(6, raw)) : 0;
}

function nativePlaybackSettings() {
  const volume = Number(state.localPlayerVolume);
  return {
    volume: Number.isFinite(volume) ? Math.max(0, Math.min(4, volume)) : 1,
    muted: Boolean(state.localPlayerMuted),
    keyShift: nativeKeyShift(),
    avDelayMs: currentAvOffsetMs(),
  };
}

const NATIVE_SETTINGS_RETRY_MS = 1000;
const NATIVE_SETTINGS_RETRIES = 5;

// Volume, mute, key shift and signed AV delay follow the same Rust/local
// settings that drive Legacy; changes are pushed only when they differ. A
// rejected update keeps the request unacknowledged and is retried.
function syncNativePlaybackSettings(session = state.hostPlaybackSession) {
  const controller = session?.native;
  if (!controller || controller.disposed) return false;
  const settings = nativePlaybackSettings();
  const key = JSON.stringify(settings);
  if (key === session.nativeSettingsKey) return false;
  session.nativeSettingsKey = key;
  controller.applySettings(settings).then((applied) => {
    if (session.native !== controller || controller.disposed) return;
    if (applied) {
      session.nativeSettingsRetries = 0;
      return;
    }
    if (session.nativeSettingsKey === key) session.nativeSettingsKey = null;
    recordPlaybackTrace("native-settings-rejected", controller.settingsFailure?.() || "");
    const retries = Number(session.nativeSettingsRetries || 0);
    if (retries >= NATIVE_SETTINGS_RETRIES) return;
    session.nativeSettingsRetries = retries + 1;
    window.setTimeout(() => syncNativePlaybackSettings(session), NATIVE_SETTINGS_RETRY_MS);
  });
  return true;
}

function activateNativeVideoSurface(stage, engine = "") {
  deactivateNativeVideoSurface();
  const native = nativePlaybackModule();
  if (!native || !stage) return;
  document.documentElement.dataset.nativeVideo = "active";
  // Desktop engines overlay their fullscreen transport; mobile keep their own.
  if (engine) document.documentElement.dataset.nativeVideoEngine = engine;
  state.nativeSurfaceTracker = native.createSurfaceTracker(stage, {
    label: "host",
    shown: () => !nativeAudienceSurfaceActive(),
    onMeasure: () => updateNativeVideoHoles(),
    onError: error => {
      const session = state.hostPlaybackSession;
      if (session?.nativeStage === stage) failNativeHostPlayback(session, error?.code || "native-surface-unavailable");
    },
  });
  updateNativeVideoHoles();
}

function deactivateNativeVideoSurface() {
  state.nativeSurfaceTracker?.dispose();
  state.nativeSurfaceTracker = null;
  if (document.documentElement.dataset.nativeVideo) {
    delete document.documentElement.dataset.nativeVideo;
  }
  if (document.documentElement.dataset.nativeVideoEngine) {
    delete document.documentElement.dataset.nativeVideoEngine;
  }
  document.documentElement.style.removeProperty("--native-video-hole");
  elements.playerPanel?.style.removeProperty("--native-video-panel-hole");
  if (state.nativeHoleFrame) window.cancelAnimationFrame(state.nativeHoleFrame);
  state.nativeHoleFrame = null;
}

function roundedRectPath(x, y, width, height, radius) {
  const r = Math.max(0, Math.min(radius, width / 2, height / 2));
  const f = value => Math.round(value * 100) / 100;
  return `M${f(x + r)} ${f(y)}H${f(x + width - r)}A${f(r)} ${f(r)} 0 0 1 ${f(x + width)} ${f(y + r)}`
    + `V${f(y + height - r)}A${f(r)} ${f(r)} 0 0 1 ${f(x + width - r)} ${f(y + height)}`
    + `H${f(x + r)}A${f(r)} ${f(r)} 0 0 1 ${f(x)} ${f(y + height - r)}V${f(y + r)}`
    + `A${f(r)} ${f(r)} 0 0 1 ${f(x + r)} ${f(y)}Z`;
}

// Page and panel backgrounds are painted by pseudo-elements with an even-odd
// hole at the stage, so the native frame below shows only there while every
// DOM overlay keeps painting above it.
function updateNativeVideoHoles() {
  if (state.nativeHoleFrame) return;
  state.nativeHoleFrame = window.requestAnimationFrame(() => {
    state.nativeHoleFrame = null;
    const stage = state.hostPlaybackSession?.nativeStage;
    if (document.documentElement.dataset.nativeVideo !== "active" || !stage?.isConnected) return;
    const frame = elements.playerFrame?.getBoundingClientRect();
    if (!frame) return;
    const radius = Number.parseFloat(getComputedStyle(elements.playerFrame).borderTopLeftRadius) || 0;
    const width = Math.max(document.documentElement.clientWidth, window.innerWidth);
    const height = Math.max(document.documentElement.clientHeight, window.innerHeight);
    const hole = roundedRectPath(frame.x, frame.y, frame.width, frame.height, radius);
    document.documentElement.style.setProperty(
      "--native-video-hole",
      `path(evenodd, "M0 0H${width}V${height}H0Z ${hole}")`,
    );
    const panel = elements.playerPanel?.getBoundingClientRect();
    if (panel) {
      const local = roundedRectPath(frame.x - panel.x, frame.y - panel.y, frame.width, frame.height, radius);
      elements.playerPanel.style.setProperty(
        "--native-video-panel-hole",
        `path(evenodd, "M-1 -1H${panel.width + 1}V${panel.height + 1}H-1Z ${local}")`,
      );
    }
  });
}

function shouldMountNativeHostPlayback(session) {
  return Boolean(
    nativePlaybackEngineSelected()
    && session?.playbackProgram?.artifact_set_id
  );
}

function mountNativeHostPlaybackSession(session, currentItem, mountData) {
  const native = nativePlaybackModule();
  const program = Object.freeze({ ...session.playbackProgram, playback_generation: session.playbackGeneration });
  const engine = selectedMediaEngine();
  const controller = native.createController({
    program,
    engine,
    clientId: state.clientId,
    settings: nativePlaybackSettings(),
    onObservation: observation => handleNativePlaybackObservation(session, observation),
  });
  const stage = document.createElement("div");
  stage.className = "native-video-stage";
  stage.dataset.playerRole = "native-video";
  stage.dataset.playerItemId = currentItem.id;
  stage.setAttribute("aria-hidden", "true");
  session.engine = engine;
  session.native = controller;
  session.nativeStage = stage;
  session.nativeSettingsKey = JSON.stringify(nativePlaybackSettings());
  session.video = controller.video;
  session.audio = controller.audio;
  controller.video.dataset.playerItemId = currentItem.id;
  controller.audio.dataset.playerItemId = currentItem.id;
  session.mountData = mountData;
  controller.loadPort = () => beginNativeHostPlaybackLoading(session);
  session.mediaBackend = native.createNativePlaybackAdapter({
    program,
    engine,
    controller,
    current: () => (isCurrentHostPlaybackSession(session, controller.video, controller.audio) ? program : null),
  });
  replaceHostPlayerView(stage);
  activateNativeVideoSurface(stage, engine);
  if (["android", "ios", "macos", "windows"].includes(engine)) renderPresentationHostSurface(session);
  // The engine status names the engine that now plays.
  renderMediaEngineSettings();
  return { video: controller.video, audio: controller.audio };
}

function beginNativeHostPlaybackLoading(session) {
  const wait = awaitNativeRetirement(session, beginNativeHostPlaybackLoading);
  if (wait) return wait;
  if (
    !isCurrentHostPlaybackSession(session, session?.video, session?.audio)
    || !session.native
    || session.phase !== "binding"
    || session.loadingStarted
    || !session.mountData?.videoUrl
    || !session.mountData?.audioUrl
  ) {
    return false;
  }
  session.loadingStarted = true;
  const restore = session.playbackRestore;
  session.playbackRestore = null;
  const itemId = session.video.dataset.playerItemId || "";
  const play = Boolean(session.logicalPlayIntent) && !shouldHoldCurrentItemForTransition(itemId);
  const startSeconds = restore && Number.isFinite(restore.currentTime) ? Math.max(0, restore.currentTime) : 0;
  session.nativeLoadStartedAt = performance.now();
  session.native.load({
    videoUrl: session.mountData.videoUrl,
    audioUrl: session.mountData.audioUrl,
    startSeconds,
    play,
  }).then((accepted) => {
    if (!accepted) failNativeHostPlayback(session, session.native?.failure() || "load-rejected");
  }, () => failNativeHostPlayback(session, "load-failed"));
  return true;
}

function commitNativeHostPlaybackReady(session) {
  if (
    state.hostPlaybackSession !== session
    || !session.native
    || session.readyCommitted
    || !isCurrentHostPlaybackSession(session, session.video, session.audio)
  ) {
    return false;
  }
  session.readyCommitted = true;
  session.initialIntentApplied = true;
  session.readyCommitCount += 1;
  session.mediaBackend?.observe(session.mediaBackend.program, { type: "ready" });
  setHostPlaybackSessionPhase(session, "ready-paused");
  const itemId = session.video.dataset.playerItemId || "";
  if (shouldHoldCurrentItemForTransition(itemId)) {
    state.localShouldBePlaying = false;
    void session.native.pause();
  } else {
    state.localShouldBePlaying = Boolean(session.logicalPlayIntent);
  }
  publishPresentationPlaybackState(session, { force: true }).catch(() => {});
  if (Number(state.data?.player_control_command?.seq) > Number(state.lastAppliedPlayerControlSeq || 0)) {
    applyRemotePlayerControl(state.data.player_control_command, state.data.current_item,
      frontendPlaybackMode(state.data.playback_mode));
  }
  return true;
}

function handleNativePlaybackObservation(session, observation) {
  if (!isCurrentHostPlaybackSession(session, session.video, session.audio) || !session.native) {
    return;
  }
  const itemId = session.video.dataset.playerItemId || "";
  switch (observation.type) {
    case "ready":
      commitNativeHostPlaybackReady(session);
      break;
    case "playing":
      if (!session.readyCommitted) commitNativeHostPlaybackReady(session);
      if (session.logicalPlayIntent === false || shouldHoldCurrentItemForTransition(itemId)) {
        void session.native.pause();
        break;
      }
      setHostPlaybackSessionPhase(session, "playing");
      if (session.nativeLoadStartedAt) {
        recordPlaybackTrace("native-first-playing", `${Math.round(performance.now() - session.nativeLoadStartedAt)}ms`);
        session.nativeLoadStartedAt = 0;
      }
      if (session.presentationFeedbackPlayPending) {
        session.presentationFeedbackPlayPending = false;
        showPresentationOperationFeedback({ kind: "play", value: "" });
      }
      break;
    case "paused":
      if (observation.intent === false) {
        session.logicalPlayIntent = false;
        state.localShouldBePlaying = false;
        session.presentationFeedbackPlayPending = false;
      }
      if (session.readyCommitted && session.phase === "playing") setHostPlaybackSessionPhase(session, "paused");
      break;
    case "eos":
      handleNativePlaybackEnded(session).catch(() => {});
      break;
    case "error":
      if (observation.fatal) {
        failNativeHostPlayback(session, observation.code);
        return;
      }
      if (observation.code === "stalled") recoverNativePlaybackStall(session);
      break;
    default:
      break;
  }
  if (state.hostPlaybackSession === session) {
    reportPlayerStatus(itemId, session.video, session);
    if (observation.type === "position") reportPlayerStatusHeartbeat(itemId, session.video, session);
  }
}

// The engine only observes the drained end. The existing generation-checked
// Host transition owns history and the single automatic advance.
async function handleNativePlaybackEnded(session) {
  if (
    state.localPlaybackEndHandled
    || !state.localShouldBePlaying
    || session.logicalPlayIntent === false
    || !isCurrentHostPlaybackSession(session, session.video, session.audio)
    || !session.readyCommitted
  ) {
    return false;
  }
  if (shouldHoldCurrentItemForTransition(state.data?.current_item)) return false;
  state.localPlaybackEndHandled = true;
  session.mediaBackend?.observe(session.mediaBackend.program, { type: "eos", drained: true });
  state.localShouldBePlaying = false;
  session.seekResumePending = false;
  reportPlayerStatus(session.video.dataset.playerItemId || "", session.video, session);
  await handleLocalPlaybackEnded("media-ended", session);
  return true;
}

function setNativePlaybackIntent(session, shouldPlay, { source = "", userGesture = false } = {}) {
  const controller = session?.native;
  if (!controller) return false;
  const itemId = session.video.dataset.playerItemId || "";
  const nextIntent = Boolean(shouldPlay);
  const changedIntent = session.logicalPlayIntent !== nextIntent;
  session.logicalPlayIntent = nextIntent;
  if (source) recordPlaybackTrace("native-intent", `${source}:${nextIntent ? "play" : "pause"}`);
  void userGesture;
  if (!nextIntent) session.presentationFeedbackPlayPending = false;
  if (shouldHoldCurrentItemForTransition(itemId)) {
    state.localShouldBePlaying = false;
    void controller.pause();
    return true;
  }
  state.localShouldBePlaying = nextIntent;
  if (!session.readyCommitted) return true;
  if (nextIntent) {
    if (changedIntent) session.presentationFeedbackPlayPending = true;
    if (controller.ended()) {
      // A replay after the drained end is an explicit seek to the start.
      void controller.seek(0, true);
    } else {
      void controller.play().catch(() => {});
    }
  } else {
    void controller.pause();
    setHostPlaybackSessionPhase(session, "paused");
    if (changedIntent) showPresentationOperationFeedback({ kind: "pause", value: "" });
  }
  reportPlayerStatus(itemId, session.video, session);
  return true;
}

function beginNativePlayerSeek(session, options = {}) {
  const controller = session?.native;
  if (!controller) return false;
  const itemId = session.video.dataset.playerItemId || "";
  const resumeAfterSeek = Boolean(options.resumeAfterSeek && !shouldHoldCurrentItemForTransition(itemId));
  const updateIntent = options.updateIntent !== false;
  const target = Number.isFinite(options.targetTime) ? Math.max(0, options.targetTime) : controller.position();
  const callback = typeof options.onSettled === "function" ? options.onSettled : null;
  session.seekSettling = true;
  session.seekUpdatesLogicalIntent = updateIntent;
  if (updateIntent) {
    session.logicalPlayIntent = resumeAfterSeek;
    state.localShouldBePlaying = resumeAfterSeek;
  }
  const playIntent = updateIntent ? resumeAfterSeek : Boolean(session.logicalPlayIntent);
  const sequence = (session.nativeSeekSequence = Number(session.nativeSeekSequence || 0) + 1);
  controller.seek(target, playIntent).then((applied) => {
    if (session.nativeSeekSequence === sequence) session.seekSettling = false;
    if (!isCurrentHostPlaybackSession(session, session.video, session.audio)) {
      callback?.(false);
      return;
    }
    callback?.(Boolean(applied));
    if (applied && updateIntent && options.presentationFeedback !== false && Number.isFinite(options.targetTime)) {
      showPresentationOperationFeedback({ kind: "seek", value: target === 0 ? "0:00" : formatDurationSeconds(target) });
    }
    reportPlayerStatus(itemId, session.video, session);
  }, () => {
    if (session.nativeSeekSequence === sequence) session.seekSettling = false;
    callback?.(false);
  });
  return true;
}

// A non-fatal stall (position frozen while playing) is recovered once per
// program by an accurate seek to the current position; a second stall falls
// back to Legacy through the bounded failure path.
function recoverNativePlaybackStall(session) {
  if (session.nativeStallRecovered) {
    failNativeHostPlayback(session, "stalled");
    return;
  }
  session.nativeStallRecovered = true;
  const position = session.native.position();
  void session.native.seek(position, Boolean(session.logicalPlayIntent));
}

// Bounded fallback: one Legacy replacement of the same claimed program at the
// preserved position. The fallback stays in effect until the user explicitly
// selects the native engine again.
function failNativeHostPlayback(session, code) {
  if (state.hostPlaybackSession !== session || !session.native) return false;
  const reason = String(code || "native-error").slice(0, 120);
  state.mediaEngineFallback = { reason, at: Date.now() };
  recordPlaybackTrace("native-fallback", reason);
  setAppMessage(t("playbackEngine.fallbackNotice"), true);
  remountCurrentHostPlaybackSession(session, { reason: "fallback" });
  renderMediaEngineSettings();
  return true;
}

// Retire the current execution and remount the same claimed program, keeping
// its logical position, intent and status sequence. Ownership is retained:
// AppState refuses to re-admit a generation that was retired by this client.
function remountCurrentHostPlaybackSession(session = state.hostPlaybackSession, { reason = "switch" } = {}) {
  const currentItem = state.data?.current_item;
  if (!session || state.hostPlaybackSession !== session || !currentItem) return false;
  const position = Number(session.video?.currentTime || 0);
  const restore = session.readyCommitted || Boolean(session.native);
  state.hostPlaybackSessionCarry = {
    generation: session.playbackGeneration,
    statusSequence: Number(session.statusSequence || 0),
    reason,
  };
  if (restore && session.playbackProgram) {
    state.pendingPlaybackRestore = {
      itemId: currentItem.id,
      itemIncarnationId: session.playbackProgram.item_incarnation_id,
      variantId: session.playbackProgram.selected_audio_variant_id,
      currentTime: Number.isFinite(position) ? position : 0,
      wasPlaying: session.logicalPlayIntent !== false,
    };
  }
  retireHostPlaybackSession(session, { releaseProgramOwnership: false, preserveAdvanceDelayOverlay: true });
  render();
  return true;
}

function renderMediaEngineSettings() {
  const row = document.getElementById("playback-engine-row");
  const select = document.getElementById("playback-engine-select");
  const detail = document.getElementById("playback-engine-status");
  if (!row || !select || !detail) return;
  const status = state.mediaEngineStatus;
  const gstAvailable = Boolean(status?.gstreamer?.available);
  const androidAvailable = Boolean(status?.android?.available);
  const iosAvailable = Boolean(status?.ios?.available);
  const macosAvailable = Boolean(status?.macos?.available);
  const windowsAvailable = Boolean(status?.windows?.available);
  const available = gstAvailable || androidAvailable || iosAvailable || macosAvailable || windowsAvailable;
  const configured = status?.[status.configured]?.available ? status.configured : "legacy";
  const androidOption = select.querySelector('option[value="android"]');
  if (androidOption) {
    androidOption.hidden = status?.platform !== "android";
    androidOption.disabled = !androidAvailable;
  }
  const iosOption = select.querySelector('option[value="ios"]');
  if (iosOption) {
    iosOption.hidden = status?.platform !== "ios";
    iosOption.disabled = !iosAvailable;
    iosOption.textContent = t("playbackEngine.ios");
  }
  const macosOption = select.querySelector('option[value="macos"]');
  if (macosOption) {
    macosOption.hidden = status?.platform !== "macos";
    macosOption.disabled = !macosAvailable;
    macosOption.textContent = t("playbackEngine.macos");
  }
  const windowsOption = select.querySelector('option[value="windows"]');
  if (windowsOption) {
    windowsOption.hidden = status?.platform !== "windows";
    windowsOption.disabled = !windowsAvailable;
    windowsOption.textContent = t("playbackEngine.windows");
  }
  const gstOption = select.querySelector('option[value="gstreamer"]');
  if (gstOption) {
    gstOption.disabled = !gstAvailable;
    gstOption.hidden = ["android", "ios", "macos", "windows"].includes(status?.platform);
    gstOption.textContent = t("playbackEngine.gstreamer");
  }
  const legacyOption = select.querySelector('option[value="legacy"]');
  if (legacyOption) legacyOption.textContent = t("playbackEngine.legacy");
  if (!state.mediaEngineSwitchInFlight) select.value = configured;
  select.disabled = !available || state.mediaEngineSwitchInFlight;
  const active = activeMediaEngine();
  // The platform's own native engine: GStreamer exists only on Linux.
  const platformEngine = ["android", "ios", "macos", "windows"].includes(status?.platform) ? status.platform : "gstreamer";
  const engineName = engine => t(`playbackEngine.${engine}`);
  // The status confirms which engine actually plays and, when the selected
  // native engine is not in use, why. A Legacy choice in use needs no line.
  let text = "";
  if (!status) {
    text = t("playbackEngine.unavailablePlatform");
  } else if (!available) {
    const reason = status[platformEngine]?.reason;
    text = platformEngine !== "gstreamer"
      ? t("playbackEngine.unavailableNative").replace("{engine}", engineName(platformEngine)).replace("{reason}", reason || "unavailable")
      : reason === "runtime-plugins-missing"
        ? t("playbackEngine.unavailableRuntime")
        : reason === "webview-renderer-unsupported"
          ? t("playbackEngine.unavailableRenderer")
          : t("playbackEngine.unavailablePlatform");
  } else if (state.mediaEngineFallback) {
    text = t("playbackEngine.fallbackStatus")
      .replace("{engine}", engineName(configured === "legacy" ? platformEngine : configured))
      .replace("{reason}", state.mediaEngineFallback.reason);
  } else if (configured !== "legacy" && active !== configured) {
    text = (networkOutputOwnsPlayback() ? t("playbackEngine.networkOutputStatus")
      : state.hostPlaybackSession ? t("playbackEngine.pendingStatus")
        : t("playbackEngine.selectedStatus")).replace("{engine}", engineName(configured));
  } else if (active !== "legacy") {
    text = t("playbackEngine.activeStatus").replace("{engine}", engineName(active));
  }
  if (detail.textContent !== text) detail.textContent = text;
  if (detail.hidden !== !text) detail.hidden = !text;
  row.dataset.activeEngine = active;
  row.dataset.configuredEngine = configured;
  row.dataset.fallback = state.mediaEngineFallback ? "true" : "false";
}

function bindMediaEngineSettings() {
  const select = document.getElementById("playback-engine-select");
  if (!select || select.dataset.bound === "true") return;
  select.dataset.bound = "true";
  select.addEventListener("change", (event) => {
    void changeMediaEnginePreference(event.currentTarget.value);
  });
  window.addEventListener("resize", () => updateNativeVideoHoles());
}

async function changeMediaEnginePreference(engine) {
  const native = nativePlaybackModule();
  const select = document.getElementById("playback-engine-select");
  if (!native?.available() || state.mediaEngineSwitchInFlight || !["android", "ios", "macos", "windows", "gstreamer", "legacy"].includes(engine)) return;
  state.mediaEngineSwitchInFlight = true;
  select?.setAttribute("aria-busy", "true");
  renderMediaEngineSettings();
  try {
    state.mediaEngineStatus = await native.setPreference(engine);
    // An explicit choice clears an earlier automatic fallback.
    state.mediaEngineFallback = null;
    const session = state.hostPlaybackSession;
    const wanted = selectedMediaEngine();
    if (session && activeMediaEngine(session) !== wanted && isCurrentHostPlaybackSession(session, session.video, session.audio)) {
      // Deliberate switch: reload the current track at its logical position.
      remountCurrentHostPlaybackSession(session, { reason: "switch" });
    }
  } catch (error) {
    setAppMessage(String(error?.message || error || t("playbackEngine.switchFailed")), true);
  } finally {
    state.mediaEngineSwitchInFlight = false;
    select?.removeAttribute("aria-busy");
    renderMediaEngineSettings();
  }
}

function setupNativeHostPlaybackSession(session, currentItem) {
  const { video } = session;
  ["loadedmetadata", "durationchange", "timeupdate", "play", "pause", "seeked", "ended"].forEach((eventName) => {
    addMountedPlayerListener(video, eventName, () => {
      publishPresentationPlaybackState(session, { force: eventName !== "timeupdate" }).catch(() => {});
      if (eventName === "timeupdate") {
        maybeShowRatingPromptForProgress(currentItem, video.currentTime, video.duration);
        updateNativeVideoHoles();
      }
    });
  });
  syncNativePlaybackSettings(session);
  beginHostPlaybackSessionOwnershipClaim(session);
}

function beginHostPlaybackSessionElementLoading(session) {
  const wait = awaitNativeRetirement(session, beginHostPlaybackSessionElementLoading);
  if (wait) return wait;
  if (
    !isCurrentHostPlaybackSession(session, session?.video, session?.audio)
    || session.phase !== "binding"
    || session.loadingStarted
    || !session.mountData?.videoUrl
    || !session.mountData?.audioUrl
  ) {
    return false;
  }
  session.loadingStarted = true;
  session.video.src = session.mountData.videoUrl;
  session.audio.src = session.mountData.audioUrl;
  session.video.load();
  session.audio.load();
  scheduleSplitPlaybackStartupWatchdog(session.video, session.audio);
  return true;
}

function reconcileHostPlaybackSession(currentItem) {
  const playbackGeneration = state.data?.playback_generation;
  const playbackProgram = state.data?.playback_program ?? null;
  const existing = state.hostPlaybackSession;

  if (!playbackProgram || !currentItem) {
    retireHostPlaybackSession(existing);
    state.pendingPlaybackRestore = null;
    renderEmptyHostPlaybackState();
    return { kind: "empty", session: null, video: null, audio: null };
  }

  if (
    state.hostPlaybackBootstrapRestartPending
    || state.pageHidePlaybackRestartRequired
  ) {
    if (
      !existing
      || existing.playbackGeneration !== playbackGeneration
      || !playbackProgramDescriptorsEqual(existing.playbackProgram, playbackProgram)
    ) {
      retireHostPlaybackSession(existing);
      const retiredSession = createHostPlaybackSession(
        playbackGeneration,
        playbackProgram,
      );
      setHostPlaybackSessionPhase(retiredSession, "retired");
      state.hostPlaybackSession = retiredSession;
      return {
        kind: "retired",
        session: retiredSession,
        video: null,
        audio: null,
      };
    }
    retireHostPlaybackSession(existing);
    return { kind: "retired", session: existing, video: null, audio: null };
  }

  const sameAcceptedProgram = Boolean(
    existing
    && existing.playbackGeneration === playbackGeneration
    && playbackProgramDescriptorsEqual(existing.playbackProgram, playbackProgram)
  );
  if (sameAcceptedProgram) {
    if (existing.phase === "retiring" || existing.phase === "retired") {
      return { kind: "retired", session: existing, video: null, audio: null };
    }
    if (existing.video || existing.audio) {
      if (!existing.video || !existing.audio) {
        return { kind: "inconsistent", session: existing, video: null, audio: null };
      }
      return {
        kind: "reused",
        session: existing,
        video: existing.video,
        audio: existing.audio,
      };
    }
    renderPreparingHostPlaybackState(currentItem);
    return { kind: "pending", session: existing, video: null, audio: null };
  }

  if (existing && playbackGeneration <= existing.playbackGeneration) {
    return {
      kind: "stale",
      session: existing,
      video: existing.video,
      audio: existing.audio,
    };
  }
  if (
    state.pendingPlaybackRestore
    && state.pendingPlaybackRestore.itemId !== currentItem.id
  ) {
    state.pendingPlaybackRestore = null;
  }
  captureHostPlaybackRestoreForReplacement(existing, playbackProgram, currentItem);
  const preserveAdvanceDelayOverlay = Boolean(
    hasPendingSongTransitionOverlayForItem(currentItem)
    || hasLocalAdvanceDelayOverlay()
    || (
      state.localAdvanceInFlight
      && state.manualTransitionHoldGeneration > 0
      && state.manualTransitionHoldItemId
    )
  );
  // Engine handoff already retired the old renderer. Rebind its countdown
  // to the new session before the old timer's identity guard can discard it.
  const preservedTransitionGeneration = (
    (existing || state.hostPlaybackSessionCarry?.generation === playbackGeneration)
    && hasLocalAdvanceDelayOverlay()
    && state.localAdvanceDelayItemId === currentItem.id
    && state.manualTransitionHoldItemId === currentItem.id
    && state.manualTransitionHoldGeneration > 0
  ) ? state.manualTransitionHoldGeneration : 0;
  const mountData = hostPlaybackMountData(currentItem, playbackProgram);
  retireHostPlaybackSession(existing, { preserveAdvanceDelayOverlay });

  const session = createHostPlaybackSession(playbackGeneration, playbackProgram);
  state.hostPlaybackSession = session;
  // An engine switch or fallback remounts the same generation: continue its
  // status sequence so Rust does not reject the replacement as stale.
  const carry = state.hostPlaybackSessionCarry;
  state.hostPlaybackSessionCarry = null;
  if (carry?.generation === playbackGeneration) {
    session.statusSequence = Math.max(Number(session.statusSequence || 0), Number(carry.statusSequence || 0));
  }
  session.playbackRestore = mountData.mountable
    ? claimPendingHostPlaybackRestore(session, currentItem)
    : null;
  // A different current song ends the return hold; it must not suppress a
  // later transition for an unrelated program.
  if (state.remoteModePausedItem && state.remoteModePausedItem !== currentItem.id) state.remoteModePausedItem = null;
  const pausedOnReturn = state.remoteModePausedItem === currentItem.id;
  if (mountData.mountable) state.remoteModePausedItem = null;
  session.heldForReturn = pausedOnReturn && mountData.mountable;
  session.logicalPlayIntent = !pausedOnReturn && (session.playbackRestore
    ? Boolean(session.playbackRestore.wasPlaying)
    : true);
  state.localShouldBePlaying = shouldHoldCurrentItemForTransition(currentItem)
    ? false
    : session.logicalPlayIntent;
  if (!mountData.mountable) {
    setHostPlaybackSessionPhase(session, "requested");
    renderPreparingHostPlaybackState(currentItem);
    return { kind: "pending", session, video: null, audio: null };
  }
  setHostPlaybackSessionPhase(session, "binding");
  const pair = mountHostPlaybackSessionElements(session, currentItem, mountData);
  if (preservedTransitionGeneration) {
    showSongTransitionOverlayForData(state.data, preservedTransitionGeneration, {
      preserveDeadline: true,
    });
  }
  return { kind: "mounted", session, ...pair };
}

function networkOutputOwnsPlayback() {
  return ["purek","native"].includes(state.data?.media_output?.target);
}

function syncMediaOutputComponents() {
  window.BilikaraMediaOutput?.sync(state.data, {host:true,t,
    request:(...args)=>window.BilikaraPureK?.requestOutput?.(...args) || apiPost(...args),
    openManagement:()=>document.getElementById("purek-output-manage")?.click(),
    bindHelp:bindHostContextualInfo,
    onError:(message,key,code)=>setAppMessage(message,true,key,code),
    onBusy:()=>renderPresentationHostSurface(),
    accept:snapshot=>{
      if(acceptHostStateSnapshot(snapshot))render();
      window.BilikaraPureK?.settleOutput?.();
    },
    beforeNetwork:async()=>{
      if(state.presentationSession?.mode !== "networkRenderer" && state.presentationSession?.phase !== "inactive") throw {outputKey:"mediaOutput.closeDisplay"};
      const local = state.hostPlaybackSession;
      if (["android", "ios", "macos", "windows"].includes(local?.engine) && local.native) {
        await local.native.pause();
      }
    },
  });
}

function holdLocalPlaybackForNetworkOutput() {
  if (!networkOutputOwnsPlayback()) return false;
  state.localShouldBePlaying=false;
  const session=state.hostPlaybackSession;
  if (!state.networkOutputHoldingLocal) {
    state.networkOutputHoldingLocal=true;
    state.localPlaybackStartGeneration=Number(state.localPlaybackStartGeneration||0)+1;
    if(session) {clearSplitPlaybackStartupWatchdog(session);if(session.readyCommitted)setHostPlaybackSessionPhase(session,"paused");}
  }
  if (session?.native) void session.native.pause();
  for (const media of elements.playerFrame.querySelectorAll('video:not([data-player-role="native-output"]),audio')) {
    media.bilikaraAudioClock?.stop();
    if(!media.paused) {media.dataset.bilikaraInternalPause="true";media.pause();}
  }
  return true;
}

function renderPlayer(currentItem, playbackMode) {
  handleRatingCurrentItemChange(currentItem);
  if (!state.nativeOutputPreview && globalThis.BilikaraNativeOutput) {
    state.nativeOutputPreview=BilikaraNativeOutput.create(elements.playerFrame,{
      read:async()=>{const response=await fetchHostApi('/api/player/output-preview',{headers:clientHeaders()});const body=await parseApiResponse(response,'/api/player/output-preview');if(!response.ok||!body.ok)throw new Error(body.error||t('mediaOutput.error'));return body.data;},
      feedback:body=>apiPostStateSnapshot('/api/player/output-preview',body).then(()=>render()),
      changed:()=>{renderCurrentPresentationScene();publishPresentationOutputState(state.hostPlaybackSession,{force:true});},
      error:()=>setAppMessage(t('mediaOutput.error'),true),
    });
  }
  const network=networkOutputOwnsPlayback();
  const local = state.hostPlaybackSession;
  if (network && local?.native) {
    retireHostPlaybackSession(local, { releaseProgramOwnership: false, preserveAdvanceDelayOverlay: true });
  }
  const retirement = state.localNativeRetirement || state.nativeDocumentRetirement;
  if (network && retirement) {
    // The network preview cannot start a second local sink before the native
    // one is confirmed retired.
    if (state.nativeNetworkPreviewFence !== retirement) {
      state.nativeNetworkPreviewFence = retirement;
      const notice = window.setTimeout(() => {
        if (state.nativeNetworkPreviewFence === retirement) setAppMessage(t("playbackEngine.retirementPending"), true);
      }, NATIVE_RETIREMENT_NOTICE_MS);
      retirement.then(() => {
        window.clearTimeout(notice);
        if (state.nativeNetworkPreviewFence === retirement) state.nativeNetworkPreviewFence = null;
        render();
      });
    }
    return;
  }
  void state.nativeOutputPreview?.sync(state.data,presentationCompositionActive());
  if (network) {
    holdLocalPlaybackForNetworkOutput();
    renderPresentationHostSurface();
    return;
  }
  if(state.networkOutputHoldingLocal) {
    state.networkOutputHoldingLocal=false;
  }
  const reconciliation = reconcileHostPlaybackSession(currentItem);
  if (reconciliation.kind !== "mounted") {
    const retained=reconciliation.session;
    if (["android", "ios", "macos", "windows"].includes(retained?.engine) && selectedMediaEngine() === "legacy" && retained.native) {
      remountCurrentHostPlaybackSession(retained, { reason: "presentation" });
      return;
    }
    if (retained?.native) {
      syncNativePlaybackSettings(retained);
      updateNativeVideoHoles();
    }
    if(retained?.phase==="binding" && !retained.loadingStarted) {
      if(retained.ownershipClaimed)retained.mediaBackend.load(retained.mediaBackend.program);
      else beginHostPlaybackSessionOwnershipClaim(retained);
    }
    return;
  }
  const { session, video, audio } = reconciliation;
  if (session.native) {
    setupNativeHostPlaybackSession(session, currentItem);
    return;
  }

  state.localPlayerRequestedRate = Number(video.playbackRate || 1) || 1;
  applyStoredVolumeToSplitPlayer(video, audio);
  setupAudioPitchShifter(audio);
  attachSplitPlayerDiagnostics(currentItem.id, video, audio);
  createSplitPlaybackStartOverlay(video, audio);
  ensureTauriMediaSessionHandlers();
  syncTauriMediaSessionState(video, { forcePosition: true });
  ["loadedmetadata", "durationchange", "timeupdate", "play", "pause", "seeking", "seeked", "volumechange"].forEach((eventName) => {
    addMountedPlayerListener(video, eventName, () => {
      publishPresentationPlaybackState(session, { force: eventName !== "timeupdate" }).catch(() => {});
    });
  });

  const reportCurrentVideoStatus = () => {
    reportPlayerStatus(currentItem.id, video, session);
  };

  let restoreApplied = false;
  const maybeRestorePlayback = () => {
    const pendingRestore = session.playbackRestore;
    if (
      restoreApplied
      || !pendingRestore
      || pendingRestore.itemId !== currentItem.id
      || pendingRestore.variantId !== selectedAudioVariantForItem(currentItem)?.id
    ) {
      return false;
    }

    restoreApplied = true;
    session.playbackRestore = null;
    const started = beginSplitPlayerSeek(video, audio, {
      resumeAfterSeek: false,
      allowUncommitted: true,
      updateIntent: false,
      targetTime: pendingRestore.currentTime,
      diagnosticAction: "restore-video-seek",
      onSettled: (applied) => {
        if (!applied) {
          return;
        }
        // Commit first: a status is observable only for a committed program.
        commitHostPlaybackSessionReadyPaused(session, video, audio);
        reportCurrentVideoStatus();
      },
    });
    if (!started) {
      failHostPlaybackCandidate(
        session,
        video,
        audio,
        "restore-seek-could-not-start",
      );
    }
    return true;
  };

  const synchronizeStartupPlayer = createSplitPlayerStartupSynchronizer(
    video,
    audio,
    maybeRestorePlayback,
  );
  session.retryReadiness = () => {
    if (!canRetryHostPlaybackReadiness(session)) return false;
    // Late metadata must be admitted by the same claimed program. Commit its
    // readiness synchronously so the following play calls retain this gesture.
    setHostPlaybackSessionPhase(session, "binding");
    if (!commitHostPlaybackSessionReadyPaused(session, video, audio, {applyIntent:false})) {
      setHostPlaybackSessionPhase(session, "failed");
      return false;
    }
    session.failureStage = "";
    session.startSyncTimer();
    return true;
  };

  addMountedPlayerListener(video, "loadedmetadata", () => {
    synchronizeStartupPlayer();
    reportCurrentVideoStatus();
  });

  addMountedPlayerListener(audio, "loadedmetadata", () => {
    synchronizeStartupPlayer();
  });

  addMountedPlayerListener(video, "error", () => {
    failHostPlaybackCandidate(session, video, audio, "video-error-before-readiness");
  });

  addMountedPlayerListener(audio, "error", () => {
    failHostPlaybackCandidate(session, video, audio, "audio-error-before-readiness");
  });

  addMountedPlayerListener(video, "play", () => {
    if (holdLocalPlaybackForNetworkOutput()) return;
    if (window.BilikaraAndroidPlayback?.blockStart()) return;
    // Actual resumed playback retires an earlier internal hold. A pause that
    // produced no event must not consume the user's next system-control pause.
    if (!video.paused) {
      video.bilikaraOwnedPause = false;
      delete video.dataset.bilikaraInternalPause;
    }
    if (video.dataset.bilikaraInternalPlay === "true") {
      delete video.dataset.bilikaraInternalPlay;
      return;
    }
    // Media events are queued. A play event can arrive after an owned pause
    // or a user pause; its name must not resurrect a superseded intent.
    if (video.paused) return;
    if (isLocalAdvanceHoldingItem(currentItem.id)) {
      stopMountedPlayerForAdvanceDelay(currentItem.id);
      return;
    }
    if (isSplitPlayerSeekSettling(video, audio)) {
      session.seekResumeAfterSettle = true;
      state.localShouldBePlaying = true;
      session.seekResumePending = true;
      if (!video.paused) {
        video.bilikaraOwnedPause = true;
        video.dataset.bilikaraInternalPause = "true";
        video.pause();
      }
      return;
    }
    setSplitPlaybackIntent(video, audio, true, {
      source: "native-video-play-intent",
      userGesture: globalThis.document?.documentElement?.dataset?.hostPlatform === "ios",
      synchronizeStartupPlayer,
    });
    reportCurrentVideoStatus();
  });

  addMountedPlayerListener(video, "pause", () => {
    const internalPause = video.dataset.bilikaraInternalPause === "true";
    delete video.dataset.bilikaraInternalPause;
    // A delayed pause from the previous seek/start cannot cancel the now
    // playing pair. Explicit controls commit their intent synchronously.
    if (!video.paused) return;
    // An old hold can still have a queued event when the system controls issue
    // a new pause. Its marker is valid only while that owned hold still exists.
    if (internalPause && (video.bilikaraOwnedPause || session.seekSettling
      || session.seekResumePending || session.phase !== "playing"
      || !state.localShouldBePlaying || shouldHoldCurrentItemForTransition(currentItem))) return;
    if (window.BilikaraAndroidPlayback?.blockStart()) return;
    if (session.seekResumePending) {
      return;
    }
    // Native timelines can pause before dispatching `seeking`, including
    // Chromium/WebView2 desktop controls. Preserve the seek's play intent;
    // explicit Host/Remote pauses still use setSplitPlaybackIntent directly.
    if (video.seeking) {
      return;
    }
    // Native EOS pauses are observations, not a new user pause intent. The
    // shared completion path owns advancement after the audible tail drains.
    if (video.ended) {
      return;
    }
    if (document.hidden && state.localShouldBePlaying) {
      if (session.hiddenPauseTimer) {
        window.clearTimeout(session.hiddenPauseTimer);
      }
      let hiddenPauseTimer = null;
      hiddenPauseTimer = window.setTimeout(() => {
        if (
          session.hiddenPauseTimer !== hiddenPauseTimer
          || !isCurrentHostPlaybackSession(session, video, audio)
        ) {
          return;
        }
        session.hiddenPauseTimer = null;
        if (shouldHoldCurrentItemForTransition(currentItem)) {
          return;
        }
        syncSplitPlayer(video, audio, currentAvOffsetSeconds(), true);
      }, 0);
      session.hiddenPauseTimer = hiddenPauseTimer;
      return;
    }
    setSplitPlaybackIntent(video, audio, false, { source: "native-video-pause-intent" });
    reportCurrentVideoStatus();
  });

  addMountedPlayerListener(video, "seeking", () => {
    if (video.dataset.bilikaraInternalSeek === "true") {
      return;
    }
    beginSplitPlayerSeek(video, audio, {
      resumeAfterSeek: window.BilikaraAndroidPlayback?.seekResumeIntent?.(video, audio)
        ?? (!video.paused || state.localShouldBePlaying),
      onSettled: reportCurrentVideoStatus,
    });
  });

  addMountedPlayerListener(video, "seeked", () => {
    if (video.dataset.bilikaraInternalSeek === "true") {
      delete video.dataset.bilikaraInternalSeek;
      return;
    }
    if (!settleSplitPlayerSeek(video, audio)) {
      reportCurrentVideoStatus();
    }
    maybeShowRatingPromptForProgress(currentItem, audio.bilikaraAudioClock?.time() ?? audio.currentTime, audio.duration);
  });

  addMountedPlayerListener(video, "canplay", () => {
    state.localVideoPlaybackBlocked = false;
    updateSplitPlaybackStartOverlay(video, audio);
    if (!synchronizeStartupPlayer()) {
      syncSplitPlayer(
        video,
        audio,
        currentAvOffsetSeconds(),
        !isWebKitPlaybackRuntime() && state.localVideoDeferredRecovery,
      );
    }
  });

  addMountedPlayerListener(audio, "seeked", () => {
    settleSplitPlayerSeek(video, audio);
    if (state.localVideoHeldForAudio) scheduleSplitAudioClockRecovery(video, audio);
  });

  addMountedPlayerListener(audio, "canplay", () => {
    state.localAudioPlaybackBlocked = false;
    updateSplitPlaybackStartOverlay(video, audio);
    if (!synchronizeStartupPlayer()) {
      syncSplitPlayer(video, audio, currentAvOffsetSeconds(), state.localVideoDeferredRecovery);
    }
  });

  const confirmPlayingPair = () => {
    if (session.readyCommitted && !video.paused && !audio.paused) {
      setHostPlaybackSessionPhase(session, "playing");
      confirmPresentationPlaybackFeedback(session);
      if (session.heldForReturn) reportCurrentVideoStatus();
    }
  };
  addMountedPlayerListener(video, "playing", () => {
    if(holdLocalPlaybackForNetworkOutput())return;
    state.localVideoPlaybackBlocked = false;
    confirmPlayingPair();
    if (!synchronizeStartupPlayer()) {
      syncSplitPlayer(
        video,
        audio,
        currentAvOffsetSeconds(),
        !isWebKitPlaybackRuntime() && state.localVideoDeferredRecovery,
      );
    }
  });

  addMountedPlayerListener(video, "waiting", () => {
    state.localVideoPlaybackBlocked = true;
    state.localVideoDeferredRecovery = true;
    if (!isWebKitPlaybackRuntime()) {
      syncSplitPlayer(video, audio, currentAvOffsetSeconds(), false);
    }
  });

  addMountedPlayerListener(video, "stalled", () => {
    state.localVideoPlaybackBlocked = true;
    state.localVideoDeferredRecovery = true;
    if (!isWebKitPlaybackRuntime()) {
      syncSplitPlayer(video, audio, currentAvOffsetSeconds(), false);
    }
  });

  addMountedPlayerListener(video, "timeupdate", () => {
    reportPlayerStatusHeartbeat(currentItem.id, video, session);
  });

  addMountedPlayerListener(video, "ratechange", () => {
    audio.bilikaraPitch?.reset();
    state.localPlayerRequestedRate = Number(video.playbackRate || 1) || 1;
    audio.playbackRate = state.localPlayerRequestedRate;
    syncSplitPlayer(video, audio, currentAvOffsetSeconds(), true);
  });

  addMountedPlayerListener(video, "volumechange", () => {
    handleNativePlayerVolumeChange(session, video, audio);
  });

  ["pointerenter", "pointermove", "pointerdown", "touchstart", "focus"].forEach((eventName) => {
    addMountedPlayerListener(video, eventName, (event) => {
      revealMountedPlayerControlsForUserInteraction(event);
    }, { passive: true });
  });

  addMountedPlayerListener(video, "pointerleave", (event) => {
    // Touch pointers leave at finger-up (and when entering a UA seek control),
    // unlike a desktop hover. Removing controls here cancels native scrubbing.
    if (event.pointerType === "touch" && (isAndroidNativePlaybackRuntime() || isPlayerPanelFullscreen())) return;
    if (state.playerFullscreenInteraction?.holdingPointer()) return;
    hideMountedPlayerControls();
  });

  addMountedPlayerListener(video, "ended", async () => {
    await handleSplitVideoEnded(currentItem, video, audio, reportCurrentVideoStatus);
  });

  addMountedPlayerListener(audio, "waiting", () => {
    if (isWebKitPlaybackRuntime()) {
      clearWebKitAudioStarvationTimer(session);
      let audioStarvationTimer = null;
      audioStarvationTimer = window.setTimeout(() => {
        if (
          session.audioStarvationTimer !== audioStarvationTimer
          || !isCurrentHostPlaybackSession(session, video, audio)
        ) {
          return;
        }
        session.audioStarvationTimer = null;
        state.localAudioPlaybackBlocked = true;
        syncSplitPlayer(video, audio, currentAvOffsetSeconds(), false);
      }, 200);
      session.audioStarvationTimer = audioStarvationTimer;
    } else {
      state.localAudioPlaybackBlocked = true;
      syncSplitPlayer(video, audio, currentAvOffsetSeconds(), false);
    }
  });

  addMountedPlayerListener(audio, "stalled", () => {
    if (!isWebKitPlaybackRuntime()) {
      state.localAudioPlaybackBlocked = true;
      syncSplitPlayer(video, audio, currentAvOffsetSeconds(), false);
    }
  });

  addMountedPlayerListener(audio, "playing", () => {
    if(holdLocalPlaybackForNetworkOutput())return;
    clearWebKitAudioStarvationTimer(session);
    state.localAudioPlaybackBlocked = false;
    if (state.localVideoHeldForAudio) scheduleSplitAudioClockRecovery(video, audio);
    confirmPlayingPair();
  });

  addMountedPlayerListener(audio, "ended", async () => {
    await handleSplitAudioEnded(currentItem, video, audio, reportCurrentVideoStatus);
  });

  addMountedPlayerListener(audio, "timeupdate", () => {
    maybeShowRatingPromptForProgress(currentItem, audio.bilikaraAudioClock?.time() ?? audio.currentTime, audio.duration);
  });

  session.startSyncTimer = () => {
    if (session.syncTimer !== null || !isCurrentHostPlaybackSession(session, video, audio)) return;
    const syncTimer = window.setInterval(() => {
      if (
        session.syncTimer !== syncTimer
        || !isCurrentHostPlaybackSession(session, video, audio)
      ) {
        return;
      }
      if (isSplitPlayerSeekSettling(video, audio)) {
        settleSplitPlayerSeek(video, audio);
        reportCurrentVideoStatus();
        return;
      }
      syncSplitPlayer(video, audio, currentAvOffsetSeconds(), false);
      // Reuse this generation-bound end handler when a resumed WebKit tail has
      // drained but the decoder no longer emits EOS. Its existing intent/drain/
      // in-flight guards still own the sole automatic advance.
      if (audio.bilikaraAudioClock?.isOutputComplete?.()) {
        handleSplitAudioEnded(currentItem, video, audio, reportCurrentVideoStatus).catch(() => {
          reportSplitSyncDiagnostic(currentItem.id, video, audio, "output-completion-failed", true);
        });
      }
      reportCurrentVideoStatus();
      maybeShowRatingPromptForProgress(currentItem, audio.bilikaraAudioClock?.time() ?? audio.currentTime, audio.duration);
    }, localPlayerSyncIntervalMs);
    session.syncTimer = syncTimer;
  };
  session.startSyncTimer();

  let startupTimer = null;
  startupTimer = window.setTimeout(() => {
    if (
      session.startupTimer !== startupTimer
      || !isCurrentHostPlaybackSession(session, video, audio)
    ) {
      return;
    }
    session.startupTimer = null;
    synchronizeStartupPlayer();
    reportCurrentVideoStatus();
  }, 0);
  session.startupTimer = startupTimer;
  beginHostPlaybackSessionOwnershipClaim(session);
}


function applyRemotePlayerControl(command, currentItem, playbackMode) {
  if(networkOutputOwnsPlayback())return;
  const seq = Number(command?.seq || 0);
  if (!Number.isSafeInteger(seq) || seq < 1) {
    return;
  }
  if (seq <= state.lastAppliedPlayerControlSeq) {
    // The prior response may have been lost. Retry only its ACK, never its action.
    ackRemotePlayerControl(seq);
    return;
  }

  const action = String(command?.action || "");
  const commandItemId = String(command?.item_id || "");
  const expectedPlaybackGeneration = Number(command?.playback_generation);
  const exactPlaybackProgram = Boolean(
    Number.isSafeInteger(expectedPlaybackGeneration)
    && expectedPlaybackGeneration >= 1
    && expectedPlaybackGeneration === state.data?.playback_generation
    && state.hostPlaybackSession?.playbackGeneration === expectedPlaybackGeneration
    && isCurrentHostPlaybackSession(state.hostPlaybackSession)
  );

  // A current-program command can arrive before asynchronous media binding.
  // Keep it at the native FIFO head; readiness retries it on this same owner.
  if (!exactPlaybackProgram && playbackMode === "local" && currentItem
    && expectedPlaybackGeneration === state.data?.playback_generation
    && (!commandItemId || commandItemId === currentItem.id)) return;

  if (
    exactPlaybackProgram
    && playbackMode === "local"
    && currentItem
    && (!commandItemId || commandItemId === currentItem.id)
  ) {
    if (action === "next-track") {
      requestNextTrack(expectedPlaybackGeneration, command.expected_queue_version ?? null).catch(() => {});
    } else {
      const playbackSession = state.hostPlaybackSession;
      // A native session has no media elements; its facades are the pair.
      const nativePair = playbackSession?.native ? activeLocalPlayerElements() : null;
      const video = nativePair ? nativePair.video : elements.playerFrame.querySelector("video");
      const audio = nativePair
        ? nativePair.audio
        : elements.playerFrame.querySelector('audio[data-player-role="audio"]');
      if (!video || !isCurrentHostPlaybackSession(playbackSession, video, audio)) return;
      if (video && isCurrentHostPlaybackSession(playbackSession, video, audio)) {
        // WebKit can keep a successful active pair in "starting" until its
        // initial play promises settle. Remote controls must treat that pair
        // as an established session instead of re-entering startup policy.
        const hasEstablishedTauriWebKitSession = Boolean(
          audio
          && isTauriWebKitRuntime()
          && (
            state.localPlaybackStartState === "established"
            || (
              state.localPlaybackStartState === "starting"
              && state.localShouldBePlaying
              && !video.paused
              && !audio.paused
            )
          )
        );
        if (
          hasEstablishedTauriWebKitSession
          && state.localPlaybackStartState === "starting"
        ) {
          setSplitPlaybackStartState("established", video, audio);
        }
        if (action === "toggle-play" || action === "play" || action === "pause") {
          const shouldPlay = action === "play"
            ? true
            : action === "pause"
              ? false
              : !state.localShouldBePlaying;
          if (audio) {
            if (hasEstablishedTauriWebKitSession) {
              setSplitPlaybackIntent(video, audio, shouldPlay, {
                source: "remote-toggle-intent",
              });
            } else if (action === "toggle-play") {
              // Preserve the existing pending-start contract: a legacy toggle
              // arriving while startup is unresolved confirms playback instead
              // of inverting the optimistic local intent back to pause.
              if (!requestSplitPlaybackStart(video, audio, { source: "remote-play-intent" })) {
                setSplitPlaybackIntent(video, audio, shouldPlay, {
                  source: "remote-toggle-intent",
                });
              }
            } else if (
              !shouldPlay
              || !requestSplitPlaybackStart(video, audio, { source: "remote-play-intent" })
            ) {
              setSplitPlaybackIntent(video, audio, shouldPlay, {
                source: "remote-toggle-intent",
              });
            }
          } else if (shouldPlay && video.paused) {
            state.localShouldBePlaying = true;
            video.play().catch(() => {});
          } else if (!shouldPlay && !video.paused) {
            state.localShouldBePlaying = false;
            video.pause();
          }
        } else if (action === "seek-relative" || action === "seek-absolute") {
          const deltaSeconds = Number(command?.delta_seconds || 0);
          const targetSeconds = Number(command?.target_seconds ?? 0);
          if (
            (action === "seek-relative" && Number.isFinite(deltaSeconds) && deltaSeconds !== 0)
            || (action === "seek-absolute" && Number.isFinite(targetSeconds))
          ) {
            // A handback restore names its resulting intent; apply seek and
            // intent as one transition instead of inferring it from a hold.
            const restoreIntent = action === "seek-absolute" && typeof command?.play_intent === "boolean"
              ? command.play_intent : null;
            const resumeAfterSeek = restoreIntent !== null
              ? restoreIntent
              : audio && isTauriWebKitRuntime()
                ? state.localShouldBePlaying
                : !video.paused || state.localShouldBePlaying;
            const duration = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : Number.POSITIVE_INFINITY;
            const nextTime = action === "seek-absolute"
              ? Math.max(0, targetSeconds)
              : Math.max(0, Number(video.currentTime || 0) + deltaSeconds);
            const clampedNextTime = Number.isFinite(duration)
              ? Math.min(nextTime, duration)
              : nextTime;
            if (audio) {
              const started = beginSplitPlayerSeek(video, audio, {
                resumeAfterSeek,
                targetTime: clampedNextTime,
                presentationFeedback: restoreIntent === null,
                diagnosticAction: restoreIntent === null ? "manual-video-seek" : "handback-restore-seek",
                onSettled: (applied) => {
                  if (applied) {
                    reportPlayerStatus(currentItem.id, video, playbackSession);
                  }
                },
              });
              // A replacement pair may still be binding after an audio-track
              // change. Leave this command at the native FIFO head until the
              // pair can seek; an ACK here would discard an unapplied action.
              if (started === false) return;
            } else {
              const session = state.hostPlaybackSession;
              if (session) {
                session.seekResumePending = resumeAfterSeek;
              }
              setMediaCurrentTime(video, clampedNextTime);
            }
            if (!audio && state.hostPlaybackSession?.seekResumePending) {
              video.play().catch(() => {});
            }
          }
        }
        // The existing ordered seek-to-zero + play pair is the shared Restart
        // affordance. Classify only confirmed adjacent commands on this same
        // playback owner; ordinary seeks and delayed/unrelated plays stay distinct.
        if (globalThis.BilikaraPresentationFeedback?.isRestartPair?.(playbackSession.presentationFeedbackPreviousControl, command)) {
          playbackSession.presentationFeedbackPlayKind = "restart";
          playbackSession.presentationFeedbackPlayPending = true;
          confirmPresentationPlaybackFeedback(playbackSession);
        }
        // A handback restore is not a user Restart, even at position zero.
        playbackSession.presentationFeedbackPreviousControl = typeof command?.play_intent === "boolean" ? null : {
          action, seq, item_id: commandItemId,
          playback_generation: expectedPlaybackGeneration, target_seconds: command.target_seconds, at: Date.now() };
      }
    }
  }

  if (!action) {
    return;
  }

  state.lastAppliedPlayerControlSeq = seq;
  ackRemotePlayerControl(seq);
}

async function ackRemotePlayerControl(seq) {
  const pending = state.playerControlAckInFlight ?? (state.playerControlAckInFlight = new Set());
  if (pending.has(seq)) return;
  pending.add(seq);
  try {
    await apiPost("/api/player/control-ack", { seq });
  } catch {
    // The repeated head in the next state update retries only the ACK.
  } finally {
    pending.delete(seq);
  }
}

function observedHostPlayerStatus(itemId, session, video, audio = session?.audio) {
  const normalizedItemId = String(itemId || "").trim();
  if (
    !normalizedItemId
    || !video
    || !audio
    || !isCurrentHostPlaybackSession(session, video, audio)
    || !session.readyCommitted
  ) {
    return null;
  }

  const statusSample = globalThis.BilikaraHostObservationClock?.capture(
    () => Number(video.currentTime || 0),
    { enabled: state.data?.capabilities?.ear_monitor === true, request: fetchHostApi },
  );
  const rawCurrentTime = statusSample ? statusSample.value : Number(video.currentTime || 0);
  const rawDuration = Number(video.duration);
  if (
    !Number.isFinite(rawCurrentTime)
    || rawCurrentTime < 0
    || rawCurrentTime > playerStatusMaxSeconds
    || (Number.isFinite(rawDuration) && (rawDuration < 0 || rawDuration > playerStatusMaxSeconds))
  ) {
    return null;
  }
  let observedPhase = "paused";
  if ((audio.ended || audio.bilikaraAudioClock?.isOutputComplete?.())
    && !(audio.bilikaraAudioClock && audio.bilikaraAudioClock.time() < audio.duration)) {
    observedPhase = "ended";
  } else if (hostPlaybackSessionObservedPlaying(session, video, audio)) {
    observedPhase = "playing";
  } else if (session.phase === "ready-paused") {
    observedPhase = "ready-paused";
  } else if (session.phase === "starting" || session.phase === "start-retry-wait") {
    observedPhase = "starting";
  } else if (session.phase === "needs-user-gesture") {
    observedPhase = "needs-user-gesture";
  } else if (session.phase === "failed") {
    observedPhase = "failed";
  }
  return {
    observed_phase: observedPhase,
    ...(statusSample ? { observation_timing: statusSample.timing } : {}),
    is_paused: observedPhase !== "playing",
    // Logical intent: a transient split-player hold observes "paused" while
    // playback is still intended (Rust cast handback captures this, not the hold).
    play_intent: session.logicalPlayIntent === true,
    // Observation metadata only: do not change the existing transition policy.
    transition_hold: typeof shouldHoldCurrentItemForTransition === "function"
      && shouldHoldCurrentItemForTransition(normalizedItemId),
    current_time: rawCurrentTime,
    duration: Number.isFinite(rawDuration) ? rawDuration : 0,
  };
}

function nextHostPlayerStatusSequence(session) {
  const currentSequence = Number(session?.statusSequence);
  if (
    !session
    || !Number.isSafeInteger(currentSequence)
    || currentSequence < 0
    || currentSequence >= Number.MAX_SAFE_INTEGER
  ) {
    return null;
  }
  const nextSequence = currentSequence + 1;
  if (!Number.isSafeInteger(nextSequence) || nextSequence < 1) {
    return null;
  }
  session.statusSequence = nextSequence;
  return nextSequence;
}

function sendHostPlayerStatus(session, payload, signature) {
  if (session.playerStatusInFlight) {
    // Observations describe current state, not a command FIFO. Keep one latest
    // value while the previous HTTP request completes so network scheduling
    // cannot deliver a lower status_sequence after a newer observation.
    session.pendingPlayerStatus = { payload, signature };
    return session.playerStatusRequest;
  }
  session.playerStatusInFlight = true;
  session.playerStatusRequest = apiPost("/api/player/status", payload)
    .catch(() => {
      if (session.lastReportedStatusSignature === signature) {
        session.lastReportedStatusSignature = "";
      }
    })
    .finally(() => {
      session.playerStatusInFlight = false;
      const pending = session.pendingPlayerStatus;
      session.pendingPlayerStatus = null;
      if (pending && !networkOutputOwnsPlayback()
        && isCurrentHostPlaybackSession(session, session.video, session.audio)) {
        return sendHostPlayerStatus(session, pending.payload, pending.signature);
      }
    });
  return session.playerStatusRequest;
}

function reportPlayerStatus(itemId, video, session) {
  if(networkOutputOwnsPlayback())return false;
  const observed = observedHostPlayerStatus(itemId, session, video, session?.audio);
  const playbackGeneration = Number(session?.playbackGeneration);
  if (
    !observed
    || !Number.isSafeInteger(playbackGeneration)
    || playbackGeneration < 1
  ) {
    return false;
  }

  const normalizedItemId = String(itemId || "").trim();
  syncTauriMediaSessionState(video);
  publishPresentationPlaybackState(session).catch(() => {});
  const currentItem = state.data?.current_item;
  if (currentItem && String(currentItem.id || "") === normalizedItemId) {
    maybeShowRatingPromptForProgress(
      currentItem,
      observed.current_time,
      observed.duration,
    );
  }
  const signature = [
    normalizedItemId,
    observed.observed_phase,
    observed.is_paused ? "paused" : "playing",
    Math.round(observed.current_time),
    Math.round(observed.duration),
  ].join("|");
  if (signature === session.lastReportedStatusSignature) {
    return false;
  }
  const statusSequence = nextHostPlayerStatusSequence(session);
  if (statusSequence === null) {
    return false;
  }
  session.lastReportedStatusSignature = signature;

  sendHostPlayerStatus(session, {
    playback_generation: playbackGeneration,
    status_sequence: statusSequence,
    item_id: normalizedItemId,
    ...observed,
    client_info: {
      user_agent: String(window.navigator?.userAgent || ""),
      platform: String(window.navigator?.platform || ""),
      language: String(window.navigator?.language || ""),
      vendor: String(window.navigator?.vendor || ""),
    },
  }, signature);
  return true;
}

function reportPlayerStatusHeartbeat(itemId, video, session) {
  if (
    !video
    || video.paused
    || !isCurrentHostPlaybackSession(session, video, session?.audio)
    || !session.readyCommitted
  ) {
    return;
  }
  const now = Date.now();
  if (now - Number(session.lastStatusHeartbeatAt || 0) < 5000) {
    return;
  }
  session.lastStatusHeartbeatAt = now;
  reportPlayerStatus(itemId, video, session);
}

function renderPlaylist(playlist, currentItem, cachePolicy) {
  state.renderedQueue = { playlist, version: state.data?.queue_version || "" };
  if (!playlist.length) {
    const signature = `${state.data?.current_item ? "empty-with-current" : "empty"}|${state.language}`;
    if (signature === state.playlistEmptyRenderSignature) {
      return;
    }
    state.playlistEmptyRenderSignature = signature;
    const emptyNode = document.createElement("div");
    emptyNode.className = "queue-empty";
    const title = document.createElement("p");
    title.textContent = state.data?.current_item ? t("list.emptyWithCurrentTitle") : t("list.emptyTitle");
    const hint = document.createElement("p");
    hint.textContent = state.data?.current_item ? t("list.emptyWithCurrentHint") : t("list.emptyHint");
    emptyNode.append(title, hint);
    for (const node of queueRowHeights.keys()) state.queueScrollResizeObserver?.unobserve(node);
    queueRowHeights.clear();
    queueCapacityDirty = true;
    elements.playlist.replaceChildren(emptyNode);
    scheduleQueueScrollOwnershipSync();
    return;
  }

  state.playlistEmptyRenderSignature = "";
  const existingNodes = new Map(
    [...elements.playlist.querySelectorAll(".song-item")].map((node) => [node.dataset.id, node]),
  );

  elements.playlist.querySelectorAll(".queue-empty").forEach((node) => {
    node.remove();
  });

  playlist.forEach((item, index) => {
    let node = existingNodes.get(item.id);
    if (!node) {
      node = elements.playlistTemplate.content.firstElementChild.cloneNode(true);
      applyStaticI18n(node);
      state.queueScrollResizeObserver?.observe(node);
      queueCapacityDirty = true;
    }
    if (node.dataset.id !== item.id) {
      node.dataset.id = item.id;
    }

    const badge = node.querySelector(".song-progress-badge");
    const indexLabel = node.querySelector(".song-index-label");
    const sizeLabel = node.querySelector(".song-size-label");
    const readyIndicator = node.querySelector(".song-badge-check");
    const retryButton = node.querySelector(".song-retry-button");
    const moveUpButton = node.querySelector('[data-action="move-up"]');
    const moveDownButton = node.querySelector('[data-action="move-down"]');
    const note = node.querySelector(".song-note");
    const titleNode = node.querySelector(".song-title");
    const requesterNode = node.querySelector(".song-requester");

    const badgeState = badgeStateForItem(item, index, currentItem, cachePolicy);
    const sizeText = cacheSizeLabelForItem(item);
    const ownerTooltip = ownerTooltipForEntry(item);
    const requesterText = requesterBadgeText(item.requester_name);
    const noteText = noteForItem(item);
    const staticSignature = JSON.stringify({
      title: item.display_title,
      ownerTooltip,
      requesterText,
      language: state.language,
    });
    if (node.dataset.staticSignature !== staticSignature) {
      node.dataset.staticSignature = staticSignature;
      setTextContent(titleNode, item.display_title);
      setElementTitle(node, "");
      setElementTitle(titleNode, ownerTooltip);
      setTextContent(requesterNode, requesterText);
      setClassToggle(requesterNode, "hidden", !requesterText);
      node.querySelectorAll("button").forEach((button) => {
        if (button.dataset.id !== item.id) {
          button.dataset.id = item.id;
        }
      });
    }

    const badgeDelay = badgeAnimationDelay(item.id);
    const dynamicSignature = JSON.stringify({
      index,
      badgeState,
      cacheStatus: item.cache_status,
      badgeDelay,
      badgeTitle: badgeTitleForItem(item),
      sizeText,
      noteText,
      cacheProgress: item.cache_progress,
      cacheDownloadCurrent: item.cache_download_current_bytes,
      cacheDownloadTotal: item.cache_download_total_bytes,
      progressPercent: cacheProgressPercentForItem(item),
      language: state.language,
    });
    if (node.dataset.dynamicSignature !== dynamicSignature) {
      node.dataset.dynamicSignature = dynamicSignature;
      setTextContent(indexLabel, String(index + 1));
      setClassToggle(badge, "active", badgeState === "active");
      setClassToggle(badge, "idle", badgeState === "idle");
      setClassToggle(badge, "ready", item.cache_status === "ready");
      setClassToggle(badge, "failed", item.cache_status === "failed");
      syncCacheProgressBadge(badge, item, badgeState === "active");
      if (badge.style.getPropertyValue("--badge-delay") !== badgeDelay) {
        badge.style.setProperty("--badge-delay", badgeDelay);
      }
      setClassToggle(readyIndicator, "hidden", item.cache_status !== "ready");
      setElementTitle(badge, badgeTitleForItem(item));
      setTextContent(sizeLabel, sizeText);
      setClassToggle(sizeLabel, "hidden", !sizeText);
      setTextContent(note, noteText);
      setClassToggle(note, "hidden", !noteText);
    }
    syncRetryButton(retryButton, item);
    if (moveUpButton) {
      moveUpButton.disabled = index === 0;
      moveUpButton.dataset.targetIndex = String(index - 1);
    }
    if (moveDownButton) {
      moveDownButton.disabled = index === playlist.length - 1;
      moveDownButton.dataset.targetIndex = String(index + 1);
    }

    const referenceNode = elements.playlist.children[index] || null;
    if (node !== referenceNode) {
      elements.playlist.insertBefore(node, referenceNode);
    }
    existingNodes.delete(item.id);
  });

  existingNodes.forEach((node) => {
    if (node.contains(state.openRowMenuTrigger)) {
      closeOpenMenus({ restoreFocus: false });
    }
    state.queueScrollResizeObserver?.unobserve(node);
    queueRowHeights.delete(node);
    queueCapacityDirty = true;
    node.remove();
  });
  scheduleQueueScrollOwnershipSync();
}

// Measure on content/viewport changes, never on a playback timer. Native
// overflow:auto consumes the actual scrollbar width; add only its 4px gap.
function observeHostScrollInsets(element) {
  if (!element || element.__bilikaraScrollInsets || typeof ResizeObserver !== "function") return;
  element.__bilikaraScrollInsets = true;
  let frame = 0;
  const measure = () => {
    frame = 0;
    if (!element.isConnected || element.clientHeight <= 0) return;
    element.classList.toggle("has-scroll-inset", element.scrollHeight > element.clientHeight + 1);
  };
  const schedule = () => { if (!frame) frame = requestAnimationFrame(measure); };
  const resize = new ResizeObserver(schedule);
  resize.observe(element);
  new MutationObserver(records => {
    if (records.some(record => record.target === element
      || [...record.addedNodes, ...record.removedNodes].some(node => node.nodeType === 1))) schedule();
  }).observe(element, { childList: true, subtree: true });
  document.fonts?.ready.then(schedule);
  schedule();
}

const queueRowHeights = new Map();
let queueCapacityDirty = true;

function syncQueueScrollOwnership() {
  state.queueScrollMeasureFrame = null;
  const playlist = elements.playlist;
  if (!playlist || playlist.clientHeight <= 0) {
    return false;
  }
  const stage = elements.listStage;
  // ResizeObserver and row insertion/removal own capacity measurements.
  // Ordinary progress snapshots retain the existing scroll owner.
  if (queueCapacityDirty) {
    queueCapacityDirty = false;
    const currentHeight = elements.queueCurrent.offsetHeight;
    const gap = parseFloat(getComputedStyle(stage).rowGap) || 0;
    const style = getComputedStyle(playlist);
    const stageStyle = getComputedStyle(stage);
    // Portrait lists use an in-flow tail instead of end padding on WebKit.
    // Reserve that same scroll boundary when deciding whether a full row fits.
    const trailing = Math.max(parseFloat(style.paddingBottom) || 0, parseFloat(style.scrollPaddingBottom) || 0);
    const padding = (parseFloat(style.paddingTop) || 0) + trailing
      + (parseFloat(stageStyle.paddingTop) || 0) + (parseFloat(stageStyle.paddingBottom) || 0);
    let rowHeight = 0;
    for (const height of queueRowHeights.values()) rowHeight = Math.max(rowHeight, height);
    const whole = Boolean(globalThis.BilikaraHostLayout?.isPortrait?.())
      && stage.clientHeight - currentHeight - gap - padding < rowHeight;
    const previousWhole = stage.classList.contains("is-whole-list-scrollable");
    if (whole !== previousWhole) {
      const offset = previousWhole ? stage.scrollTop : playlist.scrollTop;
      stage.classList.toggle("is-whole-list-scrollable", whole);
      if (whole) {
        stage.tabIndex = 0;
        stage.scrollTop = offset > 0 ? currentHeight + gap + offset : 0;
      } else {
        stage.removeAttribute("tabindex");
        stage.removeAttribute("role");
        stage.removeAttribute("aria-label");
        playlist.scrollTop = Math.max(0, offset - currentHeight - gap);
        stage.scrollTop = 0;
      }
    }
  }
  if (stage.classList.contains("is-whole-list-scrollable")) {
    stage.setAttribute("role", "region");
    stage.setAttribute("aria-label", t("list.title"));
  }
  const scrollable = playlist.scrollHeight > playlist.clientHeight + 1;
  playlist.classList.toggle("is-scrollable", scrollable);
  playlist.classList.toggle("is-content-fit", !scrollable);
  if (!scrollable && playlist.scrollTop !== 0) {
    playlist.scrollTop = 0;
  }
  return scrollable;
}

function scheduleQueueScrollOwnershipSync() {
  if (state.queueScrollMeasureFrame !== null) {
    return;
  }
  state.queueScrollMeasureFrame = window.requestAnimationFrame(syncQueueScrollOwnership);
}

function badgeStateForItem(item, index, currentItem, cachePolicy) {
  if (item.cache_status === "ready" || item.cache_status === "failed") {
    return item.cache_status;
  }

  if (item.cache_status === "downloading") {
    return "active";
  }
  return "idle";
}

function shouldShowRetryButton(item) {
  if (!item) {
    return false;
  }
  const itemId = String(item.id || "");
  if (!itemId) {
    return false;
  }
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

  const observedAt = hasFreshActivity
    ? now
    : Number(previous?.observedAt || 0);

  state.retryActivityById[itemId] = {
    observedAt,
    lastActivity,
    cacheSizeBytes,
    cacheProgress,
    cacheMessage,
  };

  if (observedAt <= 0) {
    return false;
  }
  return now - observedAt >= stalledRetrySeconds;
}

function syncRetryButton(button, item) {
  if (!button) {
    return;
  }
  const visible = shouldShowRetryButton(item);
  setClassToggle(button, "hidden", !visible);
  if (!visible) {
    if (button.hasAttribute("data-id")) {
      button.removeAttribute("data-id");
    }
    if (button.hasAttribute("data-item-incarnation-id")) {
      button.removeAttribute("data-item-incarnation-id");
    }
    if (button.hasAttribute("title")) {
      button.removeAttribute("title");
    }
    if (button.hasAttribute("aria-label")) {
      button.removeAttribute("aria-label");
    }
    return;
  }
  const tooltip = t("cache.retryClick");
  if (button.dataset.id !== item.id) {
    button.dataset.id = item.id;
  }
  if (button.dataset.itemIncarnationId !== item.item_incarnation_id) {
    button.dataset.itemIncarnationId = item.item_incarnation_id;
  }
  setElementTitle(button, tooltip);
  setElementAttribute(button, "aria-label", tooltip);
}

function refreshRetryButtons() {
  const data = state.data;
  if (!data) {
    return;
  }

  syncRetryButton(elements.queueCurrentRetry, data.current_item);
  const itemsById = new Map(
    (Array.isArray(data.playlist) ? data.playlist : []).map((item) => [String(item.id || ""), item]),
  );
  elements.playlist.querySelectorAll(".song-item").forEach((node) => {
    const item = itemsById.get(String(node.dataset.id || ""));
    if (!item) {
      return;
    }
    syncRetryButton(node.querySelector(".song-retry-button"), item);
  });
}

function renderHistory(history) {
  const signature = JSON.stringify({ history: history || [], language: state.language });
  if (signature === state.historyRenderSignature) {
    return;
  }
  state.historyRenderSignature = signature;
  if (elements.historyList.contains(state.openRowMenuTrigger)) {
    closeOpenMenus({ restoreFocus: false });
  }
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
    const node = elements.historyTemplate.content.firstElementChild.cloneNode(true);
    applyStaticI18n(node);
    const title = node.querySelector(".history-title");
    const requester = node.querySelector(".history-requester");
    title.textContent = entry.display_title;
    const ownerTooltip = ownerTooltipForEntry(entry);
    node.title = "";
    title.title = ownerTooltip;
    const requesterText = requesterBadgeText(entry.requester_name);
    requester.textContent = requesterText;
    requester.classList.toggle("hidden", !requesterText);
    node.querySelector(".history-time").textContent = formatHistoryTime(entry.requested_at);
    node.querySelector(".history-count").textContent = t("history.requestCount", { count: entry.request_count });
    node.querySelectorAll("button[data-action]").forEach((button) => {
      button.dataset.url = entry.resolved_url || entry.original_url;
      button.dataset.key = entry.key || "";
    });
    elements.historyList.appendChild(node);
  });
}

function badgeTitleForItem(item) {
  if (item.cache_status === "ready") {
    return t("cache.ready");
  }
  if (item.cache_status === "failed") {
    return localizedCacheMessage(item.cache_message, item.cache_status) || t("cache.failed");
  }
  return localizedCacheMessage(item.cache_message, item.cache_status) || t("cache.caching");
}

function noteForItem(item) {
  if (item.cache_status === "failed") {
    return localizedCacheMessage(item.cache_message, item.cache_status) || t("cache.failed");
  }
  return "";
}

function formatHistoryTime(timestamp) {
  if (!timestamp) {
    return t("history.justNow");
  }
  return new Date(timestamp * 1000).toLocaleString(activeLocale(), {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function ownerTooltipForEntry(entry) {
  const fullTitle = String(entry?.title || entry?.display_title || "").trim();
  const ownerName = String(entry?.owner_name || "").trim();
  const lines = [];
  if (fullTitle) {
    lines.push(fullTitle);
  }
  if (ownerName) {
    lines.push(t("owner.tooltip", { name: ownerName }));
  }
  return lines.join("\n");
}

function formatBBDownHint(bbdown) {
  if (!bbdown) {
    return t("status.unknown");
  }
  const labelMap = {
    idle: t("status.idle"),
    checking: t("status.checking"),
    installing: t("status.installing"),
    ready: t("status.ready"),
    failed: t("status.error"),
  };
  return labelMap[bbdown.state] || bbdown.state || t("status.unknown");
}

function formatCacheChipMeta(cachePolicy) {
  const limit = Number(cachePolicy?.max_cache_items || 0);
  return t("service.cacheChipMeta", { usage: formatBytes(cachePolicy?.usage_bytes || 0), limit });
}

function formatCacheUsage(cachePolicy) {
  const usage = formatBytes(cachePolicy?.usage_bytes || 0);
  const cachedItemCount = Number(cachePolicy?.cached_item_count || 0);
  return t("service.cacheUsageDetail", { usage, count: cachedItemCount });
}

function renderCacheUsageDetail(detailText) {
  if (!elements.cacheUsageDetail) {
    return;
  }
  const lines = String(detailText || "").split(/\n+/);
  const usageLine = lines.shift() || "";
  const countLine = lines.join(" ").trim();
  const usageEl = elements.cacheUsageDetail.querySelector(".cache-usage-size");
  const countEl = elements.cacheUsageDetail.querySelector(".cache-usage-count");
  if (!usageEl || !countEl) {
    setTextContent(elements.cacheUsageDetail, detailText);
    return;
  }
  setTextContent(usageEl, usageLine);
  setTextContent(countEl, countLine);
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

function syncCacheProgressBadge(badge, item, isActive) {
  if (!badge) {
    return;
  }
  const progressPercent = isActive ? cacheProgressPercentForItem(item) : null;
  const hasProgress = progressPercent !== null;
  setClassToggle(badge, "has-progress", hasProgress);
  setClassToggle(badge, "indeterminate", Boolean(isActive && !hasProgress));
  const progressValue = hasProgress ? String(Math.max(0, Math.min(100, progressPercent))) : "0";
  if (badge.style.getPropertyValue("--badge-progress-value") !== progressValue) {
    badge.style.setProperty("--badge-progress-value", progressValue);
  }
}

function cacheSizeLabelForItem(item) {
  const progressPercent = cacheProgressPercentForItem(item);
  if (progressPercent !== null) {
    return `${progressPercent}%`;
  }
  const size = Number(item.cache_size_bytes || 0);
  if (size > 0) {
    return formatCompactBytes(size);
  }
  // Native Host can publish a ready artifact without optional byte-size data.
  // Readiness comes from AppState, not from whether that metadata is present.
  if (item.cache_status === "ready") {
    return t("status.ready");
  }
  if (item.cache_status === "failed") {
    return t("status.failed");
  }
  if (item.cache_status === "downloading") {
    return t("status.caching");
  }
  if (item.cache_status === "queued" || item.cache_status === "pending") {
    return t("status.pendingCache");
  }
  return t("status.pendingCache");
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

function formatCompactBytes(value) {
  const bytes = Number(value || 0);
  if (bytes <= 0) {
    return "";
  }
  const units = ["B", "K", "M", "G", "T"];
  let size = bytes;
  let unitIndex = 0;
  while (size >= 1024 && unitIndex < units.length - 1) {
    size /= 1024;
    unitIndex += 1;
  }
  const fractionDigits = size >= 100 || unitIndex === 0 ? 0 : 1;
  return `${size.toFixed(fractionDigits)}${units[unitIndex]}`;
}

function badgeAnimationDelay(itemId) {
  const duration = 1.45;
  let hash = 0;
  for (const char of String(itemId || "")) {
    hash = (hash * 31 + char.charCodeAt(0)) % 997;
  }
  const phase = (hash * 0.013) % duration;
  return `${-phase}s`;
}

function renderBackupBanner(
  backup,
  previousSession,
  hasCurrentItem,
  queueLength,
  autoRestoredBackup,
) {
  if (!state.previousSessionPromptChecked) {
    state.previousSessionPromptChecked = true;
    state.previousSessionPromptEligible = Boolean(
      previousSession?.available
      && !autoRestoredBackup
      && !hasCurrentItem
      && queueLength === 0
    );
  } else if (state.previousSessionPromptEligible && (hasCurrentItem || queueLength > 0)) {
    state.previousSessionPromptEligible = false;
  }

  let mode = "";
  if (backup?.available && autoRestoredBackup) {
    mode = "auto_restored";
  } else if (state.previousSessionPromptEligible && previousSession?.available) {
    mode = "previous_session";
  }

  if (!mode) {
    clearBackupBannerTimer();
    state.backupBannerMode = "";
    hideBackupBanner();
    updateBackupDismissButton();
    return;
  }

  if (state.backupBannerMode !== mode) {
    state.backupBannerMode = mode;
    state.backupBannerShown = false;
  }
  if (!state.backupBannerShown) {
    state.backupBannerShown = true;
    state.backupBannerDismissed = false;
    startBackupBannerTimer();
  }

  if (mode === "previous_session") {
    elements.backupTitle.textContent = t("backup.previousSessionTag");
    elements.backupText.textContent = t("backup.previousSessionDetected", {
      count: previousSession.item_count,
    });
    elements.backupActionButton.textContent = t("backup.continuePreviousSession");
  } else if (hasCurrentItem || queueLength > 0) {
    elements.backupTitle.textContent = t("backup.tag");
    elements.backupText.textContent = t("backup.restored", { count: backup.playlist_count });
    elements.backupActionButton.textContent = t("backup.clear");
  } else {
    elements.backupTitle.textContent = t("backup.tag");
    elements.backupText.textContent = t("backup.localDetected", { count: backup.playlist_count });
    elements.backupActionButton.textContent = t("backup.clear");
  }

  if (state.backupBannerDismissed) {
    hideBackupBanner();
  } else {
    showBackupBanner();
  }
}

function clearBackupBannerMotionFrame(motion = state) {
  if (motion.backupBannerMotionFrame !== null) {
    window.cancelAnimationFrame(motion.backupBannerMotionFrame);
    motion.backupBannerMotionFrame = null;
  }
}

function clearBackupBannerMotionTimer(motion = state) {
  if (motion.backupBannerMotionTimer !== null) {
    window.clearTimeout(motion.backupBannerMotionTimer);
    motion.backupBannerMotionTimer = null;
  }
}

function showBackupBanner(banner = elements.backupBanner, motion = state) {
  clearBackupBannerMotionTimer(motion);
  banner.inert = false;
  banner.setAttribute("aria-hidden", "false");

  if (!banner.classList.contains("hidden")) {
    if (motion.backupBannerMotionFrame === null) {
      banner.classList.add("is-visible");
    }
    return;
  }

  clearBackupBannerMotionFrame(motion);
  banner.classList.remove("is-visible");
  banner.classList.remove("hidden");
  motion.backupBannerMotionFrame = window.requestAnimationFrame(() => {
    motion.backupBannerMotionFrame = null;
    if (!motion.backupBannerDismissed && !banner.classList.contains("hidden")) {
      banner.classList.add("is-visible");
    }
  });
}

function hideBackupBanner({ immediate = false, banner = elements.backupBanner, motion = state } = {}) {
  clearBackupBannerMotionFrame(motion);
  banner.classList.remove("is-visible");
  banner.inert = true;
  banner.setAttribute("aria-hidden", "true");

  if (banner.classList.contains("hidden")) {
    clearBackupBannerMotionTimer(motion);
    return;
  }
  if (motion.backupBannerMotionTimer !== null && !immediate) {
    return;
  }

  clearBackupBannerMotionTimer(motion);
  const reduceMotion = Boolean(
    window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches,
  );
  if (immediate || reduceMotion) {
    banner.classList.add("hidden");
    return;
  }

  motion.backupBannerMotionTimer = window.setTimeout(() => {
    motion.backupBannerMotionTimer = null;
    if (!banner.classList.contains("is-visible")) {
      banner.classList.add("hidden");
    }
  }, backupBannerMotionMs);
}

function startBackupBannerTimer() {
  clearBackupBannerTimer();
  state.backupBannerPaused = false;
  state.backupBannerRemainingMs = bannerAutoHideMs;
  state.backupBannerDeadline = Date.now() + state.backupBannerRemainingMs;
  updateBackupDismissButton();
  startBackupBannerCountdown();
}

function startBackupBannerCountdown() {
  clearBackupBannerCountdown();
  state.backupBannerCountdownTimer = window.setInterval(() => {
    if (state.backupBannerPaused) {
      return;
    }
    state.backupBannerRemainingMs = Math.max(0, state.backupBannerDeadline - Date.now());
    updateBackupDismissButton();
    if (state.backupBannerRemainingMs <= 0) {
      dismissBackupBanner();
    }
  }, 250);
}

function pauseBackupBannerTimer() {
  if (state.backupBannerDismissed || state.backupBannerPaused) {
    return;
  }
  state.backupBannerRemainingMs = Math.max(0, state.backupBannerDeadline - Date.now());
  state.backupBannerPaused = true;
  clearBackupBannerCountdown();
  updateBackupDismissButton();
}

function resumeBackupBannerTimer() {
  if (state.backupBannerDismissed || !state.backupBannerPaused) {
    return;
  }
  state.backupBannerPaused = false;
  state.backupBannerDeadline = Date.now() + state.backupBannerRemainingMs;
  updateBackupDismissButton();
  startBackupBannerCountdown();
}

function clearBackupBannerTimer() {
  if (state.backupBannerTimer) {
    window.clearTimeout(state.backupBannerTimer);
    state.backupBannerTimer = null;
  }
  clearBackupBannerCountdown();
  state.backupBannerDeadline = 0;
  state.backupBannerRemainingMs = bannerAutoHideMs;
  state.backupBannerPaused = false;
}

function clearBackupBannerCountdown() {
  if (state.backupBannerCountdownTimer) {
    window.clearInterval(state.backupBannerCountdownTimer);
    state.backupBannerCountdownTimer = null;
  }
}

function updateBackupDismissButton() {
  if (!elements.dismissBackupButton) {
    return;
  }
  const showCloseGlyph = state.backupBannerDismissed || state.backupDismissHover;
  elements.dismissBackupButton.classList.toggle("is-close-glyph", showCloseGlyph);
  if (showCloseGlyph) {
    elements.dismissBackupButton.innerHTML = '<svg class="close-icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="m6 6 12 12M18 6 6 18" /></svg>';
    return;
  }
  const remainingSeconds = Math.max(1, Math.ceil(state.backupBannerRemainingMs / 1000));
  elements.dismissBackupButton.textContent = `${remainingSeconds}`;
}

function dismissBackupBanner() {
  state.backupBannerDismissed = true;
  hideBackupBanner();
  clearBackupBannerTimer();
  updateBackupDismissButton();
}

let mobileExportModalLease = null;
let mobileExportReturnFocus = null;
function syncMobileExportModal(active) {
  const backdrop = elements.confirmExportBackdrop;
  elements.confirmPopover.setAttribute("aria-modal", String(active));
  if (!active) {
    backdrop?.classList.add("hidden");
    backdrop?.classList.remove("closing");
    if (mobileExportModalLease) {
      const {shell, inert, overflow, priority} = mobileExportModalLease;
      if (shell) shell.inert = inert;
      if (overflow) document.body.style.setProperty("overflow", overflow, priority);
      else document.body.style.removeProperty("overflow");
      mobileExportModalLease = null;
      const target = mobileExportReturnFocus;
      mobileExportReturnFocus = null;
      if (target?.isConnected && typeof target.focus === "function") target.focus({preventScroll:true});
    }
    return;
  }
  if (!mobileExportModalLease) {
    const shell = document.querySelector(".app-shell");
    mobileExportModalLease = {shell, inert: Boolean(shell?.inert),
      overflow: document.body.style.getPropertyValue("overflow"), priority: document.body.style.getPropertyPriority("overflow")};
    if (shell) shell.inert = true;
    document.body.style.overflow = "hidden";
    window.requestAnimationFrame(() => {
      if (mobileExportModalLease && state.confirmIntent?.type === "export-history") elements.confirmClose?.focus({preventScroll:true});
    });
  }
  backdrop?.classList.remove("hidden", "closing");
}

function openConfirm(intent) {
  mobileExportReturnFocus = null;
  state.confirmIntent = {
    ...intent,
    focusElement: intent?.focusElement || document.activeElement,
  };
  renderConfirmPopover();
}

function closeConfirm({ restoreFocus = true } = {}) {
  closeCacheAdvancedInfo();
  const focusElement = state.confirmIntent?.focusElement;
  const sourceEditor = state.confirmIntent?.sourceEditor;
  const modal = Boolean(mobileExportModalLease);
  if (modal) mobileExportReturnFocus = restoreFocus ? focusElement : null;
  state.confirmIntent = null;
  if (sourceEditor) sourceEditor.confirmation = null;
  state.confirmPopoverRenderSignature = "";
  renderConfirmPopover();
  if (!modal && restoreFocus && focusElement?.isConnected && typeof focusElement.focus === "function") {
    focusElement.focus({ preventScroll: true });
  }
}

function confirmPopoverAnchorElement(intent) {
  if (intent?.anchorElement?.isConnected) return intent.anchorElement;
  const anchorElementId = String(intent?.anchorElementId || "").trim();
  return anchorElementId ? document.getElementById(anchorElementId) : null;
}

function confirmPopoverAnchorRect(intent) {
  const anchorElement = confirmPopoverAnchorElement(intent);
  return anchorElement ? anchorElement.getBoundingClientRect() : null;
}

function confirmPopoverRenderSignature(intent) {
  if (!intent) {
    return "";
  }
  const anchorRect = confirmPopoverAnchorRect(intent);
  return JSON.stringify({
    type: intent.type || "",
    language: state.language,
    message: intent.message || "",
    primaryLabel: intent.primaryLabel || "",
    secondaryLabel: intent.secondaryLabel || "",
    sourceSelect: Boolean(intent.sourceSelect),
    pageSizeSelect: Boolean(intent.pageSizeSelect),
    hideMessage: Boolean(intent.hideMessage),
    source: normalizedHistoryExportSource(intent.source),
    pageSize: selectedConfirmHistoryExportPageSize(intent),
    x: Math.round(Number(intent.x || 0)),
    y: Math.round(Number(intent.y || 0)),
    anchorElementId: String(intent.anchorElementId || ""),
    anchorAlign: String(intent.anchorAlign || ""),
    anchorSide: String(intent.anchorSide || ""),
    anchorGap: Math.round(Number(intent.anchorGap || 0)),
    anchorLeft: anchorRect ? Math.round(anchorRect.left) : 0,
    anchorTop: anchorRect ? Math.round(anchorRect.top) : 0,
    anchorRight: anchorRect ? Math.round(anchorRect.right) : 0,
    anchorBottom: anchorRect ? Math.round(anchorRect.bottom) : 0,
    width: window.innerWidth,
    height: window.innerHeight,
  });
}

function exportDialogBounds() {
  const root = document.documentElement;
  const styles = getComputedStyle(root);
  const inset = side => Math.max(0, parseFloat(styles.getPropertyValue(`--ios-safe-${side}`)) || 0);
  const viewport = window.visualViewport;
  const x = viewport?.offsetLeft || 0, y = viewport?.offsetTop || 0;
  const width = viewport?.width || window.innerWidth, height = viewport?.height || window.innerHeight;
  const dock = document.getElementById("android-host-dock");
  const dockTop = root.dataset.hostLayout === "portrait" && dock?.getClientRects().length
    ? dock.getBoundingClientRect().top : window.innerHeight;
  return {
    left: Math.max(x, inset("left")) + 12,
    right: Math.min(x + width, window.innerWidth - inset("right")) - 12,
    top: Math.max(y, inset("top")) + 12,
    bottom: Math.min(y + height, dockTop, window.innerHeight - inset("bottom")) - 12,
  };
}

function confirmPopoverPlacement(intent, width, popoverHeight) {
  if (intent.type === "export-history") {
    const bounds = exportDialogBounds();
    return {left: bounds.left + Math.max(0, (bounds.right - bounds.left - width) / 2),
      top: bounds.top + Math.max(0, (bounds.bottom - bounds.top - popoverHeight) / 2)};
  }
  const margin = 12;
  const anchorRect = confirmPopoverAnchorRect(intent);
  const maxLeft = Math.max(margin, window.innerWidth - width - margin);
  const maxTop = Math.max(margin, window.innerHeight - popoverHeight - margin);
  const anchorGap = Number.isFinite(Number(intent.anchorGap)) ? Number(intent.anchorGap) : 10;
  let rawLeft = Number(intent.x || 0);
  let rawTop = Number(intent.y || 0);

  if (anchorRect) {
    const align = String(intent.anchorAlign || "end");
    rawTop = anchorRect.bottom + anchorGap;
    if (align === "start") {
      rawLeft = anchorRect.left;
    } else if (align === "center") {
      rawLeft = anchorRect.left + ((anchorRect.width - width) / 2);
    } else {
      rawLeft = anchorRect.right - width;
    }

    const aboveTop = anchorRect.top - popoverHeight - anchorGap;
    if ((intent.anchorSide === "above" || rawTop + popoverHeight > window.innerHeight - margin) && aboveTop >= margin) {
      rawTop = aboveTop;
    }
  }

  const left = Math.min(Math.max(rawLeft, margin), maxLeft);
  if (!anchorRect) {
    return {
      left,
      top: Math.min(Math.max(rawTop, margin), maxTop),
    };
  }

  return {
    left,
    top: Math.min(Math.max(rawTop, margin), maxTop),
  };
}

function renderConfirmPopover() {
  const intent = state.confirmIntent;
  if (!intent) {
    state.confirmPopoverRenderSignature = "";
    const popover = elements.confirmPopover;
    if (!popover.classList.contains("hidden") && !popover.classList.contains("closing")) {
      const closing = popover.__bilikaraCloseSequence = (popover.__bilikaraCloseSequence || 0) + 1;
      popover.classList.add("closing");
      popover.inert = true;
      if (mobileExportModalLease) elements.confirmExportBackdrop?.classList.add("closing");
      const animations = [...(popover.getAnimations?.() || []), ...(elements.confirmExportBackdrop?.getAnimations?.() || [])];
      Promise.allSettled(animations.map(animation => animation.finished)).then(() => {
        if (state.confirmIntent || popover.__bilikaraCloseSequence !== closing) return;
        popover.classList.add("hidden");
        popover.classList.remove("closing");
        popover.inert = false;
        syncMobileExportModal(false);
      });
    } else if (popover.classList.contains("hidden")) syncMobileExportModal(false);
    return;
  }

  elements.confirmPopover.classList.remove("closing");
  elements.confirmPopover.inert = false;
  elements.confirmPopover.__bilikaraCloseSequence = (elements.confirmPopover.__bilikaraCloseSequence || 0) + 1;

  const renderSignature = confirmPopoverRenderSignature(intent);
  if (
    renderSignature === state.confirmPopoverRenderSignature &&
    !elements.confirmPopover.classList.contains("hidden")
  ) {
    return;
  }
  state.confirmPopoverRenderSignature = renderSignature;

  const hasSecondaryAction = Boolean(intent.secondaryLabel);
  const hasSourceSelect = Boolean(intent.sourceSelect);
  const hasPageSizeSelect = Boolean(intent.pageSizeSelect);
  const hideMessage = Boolean(intent.hideMessage);
  const isExport = intent.type === "export-history";
  syncMobileExportModal(isExport && ["android", "ios"].includes(document.documentElement.dataset.hostPlatform));
  const title = isExport ? t("history.exportTitle")
    : intent.type === "install-app-update" ? t("service.appUpdate")
      : intent.type === "remove-sources" ? t("sources.removeSelected") : "";
  if (elements.confirmTitle) {
    elements.confirmTitle.textContent = title;
    elements.confirmTitle.classList.toggle("hidden", !title);
  }
  elements.confirmPopover.classList.toggle("has-title", Boolean(title));
  elements.confirmCancel.classList.toggle("hidden", isExport);
  elements.confirmPopover.classList.toggle("is-export", isExport);
  elements.confirmPopover.setAttribute("aria-labelledby", title ? "confirm-title" : "confirm-text");

  elements.confirmText.textContent = intent.message || "";
  const manualUpdate = document.getElementById("confirm-manual-update");
  if (manualUpdate) {
    manualUpdate.classList.toggle("hidden", intent.type !== "install-app-update");
    if (intent.type === "install-app-update") {
      const [before, after] = t("service.manualUpdateDownload").split("{releases}");
      const link = document.createElement("a");
      link.textContent = "GitHub Releases";
      link.href = "https://github.com/VZRXS/bilikara/releases";
      link.target = "_blank";
      link.rel = "noopener noreferrer";
      link.addEventListener("click", (event) => {
        event.preventDefault();
        openExternalUrl(link.href);
      });
      manualUpdate.replaceChildren(document.createTextNode(before), link, document.createTextNode(after || ""));
    } else manualUpdate.textContent = "";
  }
  elements.confirmText.classList.toggle("hidden", hideMessage);
  if (elements.confirmSource) {
    elements.confirmSource.classList.toggle("hidden", !hasSourceSelect);
    if (hasSourceSelect) {
      elements.confirmSource.value = normalizedHistoryExportSource(intent.source);
    }
  }
  if (elements.confirmPageSize) {
    elements.confirmPageSize.classList.toggle("hidden", !hasPageSizeSelect);
    if (hasPageSizeSelect) {
      elements.confirmPageSize.value = String(selectedConfirmHistoryExportPageSize(intent));
    }
  }
  const sourceField = document.getElementById("confirm-source-field");
  const pageSizeField = document.getElementById("confirm-page-size-field");
  sourceField?.classList.toggle("hidden", !hasSourceSelect);
  pageSizeField?.classList.toggle("hidden", !hasPageSizeSelect);
  const shouldGroupExportControls = hasSourceSelect && hasPageSizeSelect && elements.confirmSource && elements.confirmPageSize;
  if (shouldGroupExportControls) {
    let controls = elements.confirmPopover.querySelector(".confirm-export-controls");
    if (!controls) {
      controls = document.createElement("div");
      controls.className = "confirm-export-controls";
      sourceField.before(controls);
    }
    controls.append(sourceField, pageSizeField);
  } else {
    const controls = elements.confirmPopover.querySelector(".confirm-export-controls");
    if (controls) {
      controls.before(sourceField, pageSizeField);
      controls.remove();
    }
  }
  elements.confirmOk.textContent = isExport ? t("history.exportImage") : intent.primaryLabel || t("common.confirm");
  if (elements.confirmSecondary) {
    elements.confirmSecondary.textContent = isExport ? t("history.exportCsv") : intent.secondaryLabel || "";
    elements.confirmSecondary.classList.toggle("hidden", !hasSecondaryAction);
  }
  elements.confirmPopover.classList.toggle("confirm-popover-wide", hasSourceSelect || hasPageSizeSelect);
  if (isExport) {
    const bounds = exportDialogBounds();
    elements.confirmPopover.style.maxWidth = `${Math.max(0, bounds.right - bounds.left)}px`;
    elements.confirmPopover.style.maxHeight = `${Math.max(0, bounds.bottom - bounds.top)}px`;
  } else {
    elements.confirmPopover.style.removeProperty("max-width");
    elements.confirmPopover.style.removeProperty("max-height");
  }
  elements.confirmPopover.style.left = "0px";
  elements.confirmPopover.style.top = "0px";
  elements.confirmPopover.style.visibility = "hidden";
  elements.confirmPopover.classList.remove("hidden");
  // Animation transforms must not shrink the dimensions used to clamp the
  // finished card inside the viewport.
  const { left, top } = confirmPopoverPlacement(intent, elements.confirmPopover.offsetWidth, elements.confirmPopover.offsetHeight);
  elements.confirmPopover.style.left = `${left}px`;
  elements.confirmPopover.style.top = `${top}px`;
  elements.confirmPopover.style.removeProperty("visibility");
}

function anchorPointForEvent(event, fallbackElement) {
  if (typeof event.clientX === "number" && typeof event.clientY === "number") {
    return {
      x: event.clientX + 10,
      y: event.clientY + 10,
    };
  }
  const rect = fallbackElement.getBoundingClientRect();
  return {
    x: rect.right - 20,
    y: rect.bottom + 8,
  };
}

let confirmPopoverPositionFrame = 0;

function scheduleConfirmPopoverPositionSync() {
  if (!state.confirmIntent || confirmPopoverPositionFrame) {
    return;
  }
  confirmPopoverPositionFrame = window.requestAnimationFrame(() => {
    confirmPopoverPositionFrame = 0;
    if (!state.confirmIntent) {
      return;
    }
    state.confirmPopoverRenderSignature = "";
    renderConfirmPopover();
  });
}

function clearDropIndicators() {
  elements.playlist.querySelectorAll(".song-item").forEach((node) => {
    node.classList.remove("dragging", "drop-before", "drop-after");
  });
}

function clearDragState() {
  state.dragItemId = "";
  state.dragTargetId = "";
  state.dragTargetAfter = false;
  clearDropIndicators();
}

function escapeSelector(value) {
  if (window.CSS && typeof window.CSS.escape === "function") {
    return window.CSS.escape(value);
  }
  return String(value).replaceAll('"', '\\"');
}

function focusPlaylistItemMenuTrigger(itemId) {
  const normalizedId = String(itemId || "");
  if (!normalizedId) {
    return false;
  }
  const trigger = elements.playlist.querySelector(
    `.song-item[data-id="${escapeSelector(normalizedId)}"] [data-action="toggle-menu"]`,
  );
  if (!trigger) {
    return false;
  }
  trigger.focus({ preventScroll: true });
  return true;
}

function syncDropIndicators() {
  clearDropIndicators();
  if (!state.dragItemId) {
    return;
  }

  const draggingNode = elements.playlist.querySelector(
    `.song-item[data-id="${escapeSelector(state.dragItemId)}"]`,
  );
  if (draggingNode) {
    draggingNode.classList.add("dragging");
  }

  if (state.dragTargetId) {
    const targetNode = elements.playlist.querySelector(
      `.song-item[data-id="${escapeSelector(state.dragTargetId)}"]`,
    );
    if (targetNode) {
      targetNode.classList.add(state.dragTargetAfter ? "drop-after" : "drop-before");
    }
    return;
  }
}

function escapeHtml(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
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

async function submitAddRequest(url, position, options = {}) {
  return apiPostStateSnapshot("/api/playlist/add", {
    url,
    position,
    requester_name: String(options.requesterName || ""),
    allow_repeat: Boolean(options.allowRepeat),
    selected_video_page: Number.isInteger(options.selectedVideoPage) ? options.selectedVideoPage : undefined,
    selected_audio_pages: Array.isArray(options.selectedAudioPages) ? options.selectedAudioPages : undefined,
  });
}

function currentBindingSelection() {
  if (!state.bindingIntent) {
    return { selectedVideoPage: null, selectedAudioPages: [] };
  }
  const selectedVideo = elements.bindingVideoOptions.querySelector('input[name="binding-video-page"]:checked');
  const selectedAudioPages = [...elements.bindingAudioOptions.querySelectorAll('input[name="binding-audio-page"]:checked')]
    .map((input) => Number(input.value || 0))
    .filter((page) => page > 0);
  return {
    selectedVideoPage: selectedVideo ? Number(selectedVideo.value || 0) : null,
    selectedAudioPages,
  };
}

function closeBindingModal({ restoreFocus = true } = {}) {
  const opener = state.bindingIntent?.focusElement;
  state.bindingIntent = null;
  elements.bindingModal?.classList.add("hidden");
  if (restoreFocus && opener?.isConnected) {
    opener.focus({ preventScroll: true });
  }
}

function renderBindingOption(inputType, name, entry, checked) {
  const label = document.createElement("label");
  label.className = "selection-option";

  const input = document.createElement("input");
  input.type = inputType;
  input.name = name;
  input.value = String(entry.page);
  input.checked = checked;

  const copy = document.createElement("div");
  const title = document.createElement("div");
  title.className = "selection-option-title";
  title.textContent = `P${entry.page} · ${entry.part}`;
  const meta = document.createElement("div");
  meta.className = "selection-option-meta";
  meta.dataset.durationSeconds = String(entry.duration || 0);
  meta.textContent = entry.duration > 0 ? t("player.durationSeconds", { seconds: entry.duration }) : t("player.durationUnknown");
  copy.append(title, meta);

  label.append(input, copy);
  return label;
}

function openBindingModal(intent, payload) {
  const pages = Array.isArray(payload?.pages) ? payload.pages : [];
  if (!pages.length) {
    setRequestActionMessage(t("binding.readFailed"), true);
    return;
  }
  state.bindingIntent = {
    ...intent,
    binding: payload,
    focusElement: intent?.focusElement || document.activeElement,
  };
  elements.bindingVideoOptions.innerHTML = "";
  elements.bindingAudioOptions.innerHTML = "";

  const preferredPage = Number(payload.preferred_page || pages[0]?.page || 1);
  pages.forEach((entry) => {
    elements.bindingVideoOptions.appendChild(
      renderBindingOption("radio", "binding-video-page", entry, Number(entry.page) === preferredPage),
    );
    elements.bindingAudioOptions.appendChild(
      renderBindingOption("checkbox", "binding-audio-page", entry, false),
    );
  });
  elements.bindingModal.classList.remove("hidden");
  elements.bindingModalClose?.focus({ preventScroll: true });
}

function closeGatchaFavlistModal({ restoreFocus = true } = {}) {
  const opener = state.gatchaFavlistIntent?.focusElement;
  state.gatchaFavlistIntent = null;
  elements.gatchaFavlistModal?.classList.add("hidden");
  if (restoreFocus && opener?.isConnected) {
    opener.focus({ preventScroll: true });
  }
}

function selectedGatchaFavlistFolderIds() {
  return [...(elements.gatchaFavlistOptions?.querySelectorAll('input[name="gatcha-favlist-folder"]:checked') || [])]
    .map((input) => String(input.value || "").trim())
    .filter(Boolean);
}

function renderGatchaFavlistOption(folder) {
  const label = document.createElement("label");
  label.className = "selection-option";

  const input = document.createElement("input");
  input.type = "checkbox";
  input.name = "gatcha-favlist-folder";
  input.value = String(folder.id || "");
  input.checked = Boolean(folder.selected);

  const copy = document.createElement("div");
  const title = document.createElement("div");
  title.className = "selection-option-title";
  title.textContent = folder.title || t("favlist.folderWithId", { id: folder.id || "" });
  const meta = document.createElement("div");
  meta.className = "selection-option-meta";
  const count = Number(folder.media_count || 0);
  meta.textContent = folder.selected
    ? t("favlist.mediaCountSelected", { count: count || 0 })
    : t("favlist.mediaCount", { count: count || 0 });
  copy.append(title, meta);

  label.append(input, copy);
  return label;
}

function openGatchaFavlistModal(uid, payload, { messageTarget = "gatcha" } = {}) {
  const folders = Array.isArray(payload?.folders) ? payload.folders : [];
  if (!folders.length) {
    setGatchaUidFlowMessage(messageTarget, t("favlist.none"), true);
    return;
  }
  state.gatchaFavlistIntent = {
    uid,
    folders,
    messageTarget,
    focusElement: document.activeElement,
  };
  elements.gatchaFavlistModalText.textContent = "";
  elements.gatchaFavlistModalText.classList.add("hidden");
  document.getElementById("gatcha-favlist-count").textContent = t("favlist.folderCount", {count:folders.length});
  elements.gatchaFavlistOptions.innerHTML = "";
  folders.forEach((folder) => {
    elements.gatchaFavlistOptions.appendChild(renderGatchaFavlistOption(folder));
  });
  elements.gatchaFavlistModal.classList.remove("hidden");
}

async function confirmGatchaFavlistModal() {
  const intent = state.gatchaFavlistIntent;
  if (!intent?.uid) {
    return;
  }
  const messageTarget = intent.messageTarget || "gatcha";
  const folderIds = selectedGatchaFavlistFolderIds();
  if (!folderIds.length) {
    setGatchaUidFlowMessage(messageTarget, t("favlist.selectAtLeastOne"), true);
    return;
  }
  if (gatchaSourceBusy()) {
    setGatchaUidFlowMessage(messageTarget, gatchaTaskBusyMessage(), true);
    renderGatchaUidFace();
    return;
  }

  state.gatchaFavlistSaving = true;
  renderGatchaUidFace();
  setGatchaUidFlowLoadingMessage(messageTarget, t("favlist.pullingSelected"));
  (Array.isArray(intent.folders) ? intent.folders : []).forEach((folder) => {
    const folderId = poolConfigFolderId(folder);
    if (folderIds.includes(folderId)) window.BilikaraSourceStatus?.rememberSource({ folderId, title: folder?.title });
  });
  closeGatchaFavlistModal();
  try {
    const result = await pullGatchaFavlist(intent.uid, folderIds, intent.folders || []);
    const message = result?.queued ? t(result.duplicate ? "gatcha.sourceAlreadyQueued" : "gatcha.sourceQueued")
      : t("favlist.pullResult", {folders: result?.matched_folder_count || 0, items: result?.item_count || 0});
    if (!window.BilikaraSourceStatus.showSharingResult(elements.favlistBrowseMessage, message, result, t)) {
      setGatchaUidFlowMessage(messageTarget, message);
    }
    await refreshFavlistBrowseAfterPull();
  } catch (error) {
    setGatchaUidFlowMessage(messageTarget, error.message, true);
  } finally {
    state.gatchaFavlistSaving = false;
    renderGatchaUidFace();
  }
}

function poolConfigFolderId(folder) {
  return String(folder?.id || folder?.folder_id || "").trim();
}

function clonePoolConfigProjection(value) {
  const source = value && typeof value === "object" ? value : {};
  return {
    ...source,
    excluded_uids: Array.isArray(source.excluded_uids)
      ? source.excluded_uids.map(String)
      : [],
    excluded_favlist_folders: Array.isArray(source.excluded_favlist_folders)
      ? source.excluded_favlist_folders.map(String)
      : [],
    uid_options: Array.isArray(source.uid_options)
      ? source.uid_options.map((entry) => ({ ...entry }))
      : source.uid_options,
    favlist_folder_options: Array.isArray(source.favlist_folder_options)
      ? source.favlist_folder_options.map((entry) => ({ ...entry }))
      : source.favlist_folder_options,
  };
}

function poolConfigSetMessage(message, isError = false) {
  state.poolConfigMessage = message || "";
  state.poolConfigMessageIsError = Boolean(isError);
  if (elements.poolConfigMessage) {
    elements.poolConfigMessage.textContent = state.poolConfigMessage;
    elements.poolConfigMessage.classList.toggle("is-error", state.poolConfigMessageIsError);
  }
}

function updatePoolConfigWeightLabel() {
  const uidWeight = Math.max(0, Math.min(100, Number(elements.poolConfigWeightSlider?.value || 50)));
  const favlistWeight = 100 - uidWeight;
  setRangeFillPercent(elements.poolConfigWeightSlider, uidWeight);
  if (elements.poolConfigWeightLabel) {
    elements.poolConfigWeightLabel.textContent = t("gatcha.poolWeightValue", {
      uid: uidWeight,
      favlist: favlistWeight,
    });
  }
}

function renderPoolConfigOption({ type, id, title, meta, checked }) {
  const label = document.createElement("label");
  label.className = "selection-option pool-config-option";

  const input = document.createElement("input");
  input.type = "checkbox";
  input.name = type === "uid" ? "gatcha-pool-uid" : "gatcha-pool-favlist";
  input.value = String(id || "");
  input.checked = Boolean(checked);
  input.disabled = state.poolConfigLoading || state.poolConfigSaving;

  const copy = document.createElement("div");
  const titleEl = document.createElement("div");
  titleEl.className = "selection-option-title";
  titleEl.textContent = title || id;
  const metaEl = document.createElement("div");
  metaEl.className = "selection-option-meta";
  metaEl.textContent = meta || "";
  copy.append(titleEl, metaEl);
  label.append(input, copy);
  return label;
}

function renderPoolConfigModal() {
  const data = state.poolConfigDraft || {};
  window.BilikaraCatalogCategories?.renderScope(elements.poolConfigScope, data.scope,
    state.poolConfigSaving || !Array.isArray(data.uid_options), t);
  const excludedUids = new Set((Array.isArray(data.excluded_uids) ? data.excluded_uids : []).map(String));
  const excludedFolders = new Set((Array.isArray(data.excluded_favlist_folders) ? data.excluded_favlist_folders : []).map(String));
  const uidWeight = Math.max(0, Math.min(100, Number(data.uid_weight ?? 50)));
  const detailLoaded = Array.isArray(data.uid_options) || Array.isArray(data.favlist_folder_options);

  if (elements.poolConfigWeightSlider) {
    elements.poolConfigWeightSlider.value = String(uidWeight);
    elements.poolConfigWeightSlider.disabled = state.poolConfigLoading
      || state.poolConfigSaving
      || !detailLoaded;
  }
  updatePoolConfigWeightLabel();

  if (elements.poolConfigUidOptions) {
    elements.poolConfigUidOptions.innerHTML = "";
    const uids = Array.isArray(data.uid_options) ? data.uid_options : [];
    if (!uids.length) {
      const empty = document.createElement("p");
      empty.className = "pool-config-empty";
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
      empty.className = "pool-config-empty";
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
    if (button) button.disabled = state.poolConfigLoading || state.poolConfigSaving || !hasUidOptions;
  });
  [elements.poolConfigFavlistSelectAll, elements.poolConfigFavlistSelectNone].forEach((button) => {
    if (button) button.disabled = state.poolConfigLoading || state.poolConfigSaving || !hasFavlistOptions;
  });
  if (elements.poolConfigModalReset) {
    elements.poolConfigModalReset.disabled = state.poolConfigLoading || state.poolConfigSaving || !detailLoaded;
  }
  if (elements.poolConfigModalSave) {
    elements.poolConfigModalSave.disabled = state.poolConfigLoading || state.poolConfigSaving || !detailLoaded;
    elements.poolConfigModalSave.textContent = state.poolConfigSaving ? t("gatcha.poolSaving") : t("gatcha.poolSave");
    if (state.poolConfigSaving) {
      elements.poolConfigModalSave.setAttribute("aria-busy", "true");
    } else {
      elements.poolConfigModalSave.removeAttribute("aria-busy");
    }
  }
  if (elements.poolConfigMessage) {
    elements.poolConfigMessage.textContent = state.poolConfigMessage || "";
    elements.poolConfigMessage.classList.toggle("is-error", Boolean(state.poolConfigMessageIsError));
  }
}

async function openPoolConfigModal() {
  if (!elements.poolConfigModal || !elements.poolConfigModal.classList.contains("hidden")) {
    return;
  }
  const openGeneration = state.poolConfigOpenGeneration + 1;
  const loadSequence = state.poolConfigLoadSequence + 1;
  state.poolConfigOpenGeneration = openGeneration;
  state.poolConfigLoadSequence = loadSequence;
  state.poolConfigSaveSequence += 1;
  state.poolConfigLoading = true;
  state.poolConfigSaving = false;
  state.poolConfigOpener = document.activeElement;
  state.poolConfigRequester = selectedRequesterName();
  state.poolConfigDraft = clonePoolConfigProjection(
    {},
  );
  elements.poolConfigModal.classList.remove("hidden");
  poolConfigSetMessage(t("gatcha.poolLoading"));
  renderPoolConfigModal();
  elements.poolConfigModalClose?.focus({ preventScroll: true });
  try {
    const loaded = await fetchPoolConfig(state.poolConfigRequester);
    if (
      state.poolConfigLoadSequence !== loadSequence
      || state.poolConfigOpenGeneration !== openGeneration
      || elements.poolConfigModal.classList.contains("hidden")
    ) {
      return false;
    }
    state.poolConfigAccepted = clonePoolConfigProjection(loaded);
    state.poolConfigDraft = clonePoolConfigProjection(loaded);
    poolConfigSetMessage("");
    return true;
  } catch (error) {
    if (
      state.poolConfigLoadSequence === loadSequence
      && state.poolConfigOpenGeneration === openGeneration
      && !elements.poolConfigModal.classList.contains("hidden")
    ) {
      poolConfigSetMessage(error.message, true);
    }
    return false;
  } finally {
    if (
      state.poolConfigLoadSequence === loadSequence
      && state.poolConfigOpenGeneration === openGeneration
      && !elements.poolConfigModal.classList.contains("hidden")
    ) {
      state.poolConfigLoading = false;
      renderPoolConfigModal();
    }
  }
}

function closePoolConfigModal({ restoreFocus = true } = {}) {
  state.poolConfigOpenGeneration += 1;
  state.poolConfigLoadSequence += 1;
  state.poolConfigSaveSequence += 1;
  state.poolConfigLoading = false;
  state.poolConfigSaving = false;
  state.poolConfigDraft = null;
  elements.poolConfigModal?.classList.add("hidden");
  poolConfigSetMessage("");
  const opener = state.poolConfigOpener;
  state.poolConfigOpener = null;
  if (restoreFocus) {
    const openerIsVisible = opener?.isConnected
      && !(typeof opener.closest === "function" && opener.closest("[hidden], [inert]"));
    const focusTarget = openerIsVisible
      ? opener
      : hostWorkspaceButton(state.activeHostWorkspace);
    focusTarget?.focus({ preventScroll: true });
  }
}

function capturePoolConfigDraftFromControls() {
  if (!state.poolConfigDraft) {
    return null;
  }
  const uidWeight = Math.max(0, Math.min(100, Number(elements.poolConfigWeightSlider?.value || 50)));
  state.poolConfigDraft = {
    ...state.poolConfigDraft,
    scope: elements.poolConfigScope?.value || state.poolConfigDraft.scope,
    uid_weight: uidWeight,
    favlist_weight: 100 - uidWeight,
    excluded_uids: poolConfigExcludedValues("gatcha-pool-uid"),
    excluded_favlist_folders: poolConfigExcludedValues("gatcha-pool-favlist"),
  };
  return state.poolConfigDraft;
}

function setPoolConfigChecked(name, checked) {
  document.querySelectorAll(`input[name="${name}"]`).forEach((input) => {
    input.checked = Boolean(checked);
  });
  capturePoolConfigDraftFromControls();
}

function resetPoolConfigControls() {
  if (!state.poolConfigDraft || state.poolConfigLoading || state.poolConfigSaving) {
    return;
  }
  if (window.BilikaraCatalogCategories?.resetCatalogScope(elements.poolConfigScope)) {
    poolConfigSetMessage("");
    return;
  }
  state.poolConfigDraft = {
    ...state.poolConfigDraft,
    scope: state.poolConfigDraft.scope ? "pool" : undefined,
    uid_weight: 50,
    favlist_weight: 50,
    excluded_uids: [],
    excluded_favlist_folders: [],
  };
  poolConfigSetMessage("");
  renderPoolConfigModal();
}

function poolConfigExcludedValues(name) {
  const inputs = [...document.querySelectorAll(`input[name="${name}"]`)];
  const shown = new Set(inputs.map((input) => String(input.value || "").trim()));
  const field = name === "gatcha-pool-uid" ? "excluded_uids" : "excluded_favlist_folders";
  const retained = (state.poolConfigDraft?.[field] || []).filter((value) => !shown.has(String(value)));
  return [...new Set([...retained, ...inputs.filter((input) => !input.checked)
    .map((input) => String(input.value || "").trim()).filter(Boolean)])];
}

async function submitPoolConfigModal() {
  if (state.poolConfigSaving || state.poolConfigLoading || !state.poolConfigDraft) {
    return false;
  }
  const draft = capturePoolConfigDraftFromControls();
  const payload = {
    ...(draft.scope ? { scope: draft.scope } : {}),
    uid_weight: draft.uid_weight,
    favlist_weight: draft.favlist_weight,
    excluded_uids: [...draft.excluded_uids],
    excluded_favlist_folders: [...draft.excluded_favlist_folders],
  };
  const openGeneration = state.poolConfigOpenGeneration;
  const saveSequence = state.poolConfigSaveSequence + 1;
  state.poolConfigSaveSequence = saveSequence;
  state.poolConfigSaving = true;
  poolConfigSetMessage(t("gatcha.poolSaving"));
  renderPoolConfigModal();
  try {
    const saved = await savePoolConfig(payload, state.poolConfigRequester);
    if (
      state.poolConfigSaveSequence !== saveSequence
      || state.poolConfigOpenGeneration !== openGeneration
      || elements.poolConfigModal.classList.contains("hidden")
    ) {
      return false;
    }
    state.poolConfigAccepted = clonePoolConfigProjection(saved);
    state.poolConfigDraft = clonePoolConfigProjection(saved);
    if (state.data) {
      state.data.gatcha_pool_config = {
        scope: state.poolConfigAccepted.scope,
        uid_weight: state.poolConfigAccepted.uid_weight,
        favlist_weight: state.poolConfigAccepted.favlist_weight,
        excluded_uids: state.poolConfigAccepted.excluded_uids || [],
        excluded_favlist_folders: state.poolConfigAccepted.excluded_favlist_folders || [],
        updated_at: state.poolConfigAccepted.updated_at || 0,
      };
    }
    closePoolConfigModal();
    setAppMessage(t("gatcha.poolSaved"));
    return true;
  } catch (error) {
    if (
      state.poolConfigSaveSequence === saveSequence
      && state.poolConfigOpenGeneration === openGeneration
      && !elements.poolConfigModal.classList.contains("hidden")
    ) {
      poolConfigSetMessage(error.message, true);
    }
    return false;
  } finally {
    if (
      state.poolConfigSaveSequence === saveSequence
      && state.poolConfigOpenGeneration === openGeneration
      && elements.poolConfigModal
      && !elements.poolConfigModal.classList.contains("hidden")
    ) {
      state.poolConfigSaving = false;
      renderPoolConfigModal();
    }
  }
}

async function confirmBindingModal() {
  const intent = state.bindingIntent;
  if (!intent?.url) {
    return;
  }
  const source = intent.source || "request-form";
  const { selectedVideoPage, selectedAudioPages } = currentBindingSelection();
  if (!selectedVideoPage) {
    setRequestActionMessage(t("binding.selectVideoPart"), true);
    return;
  }
  if (!selectedAudioPages.length) {
    setRequestActionMessage(t("binding.selectAudioPart"), true);
    return;
  }

  const button = elements.bindingModalConfirm;
  let originalText = "";
  if (button) {
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
    originalText = button.textContent;
    button.textContent = t("search.adding") || "添加中...";
  }

  try {
    const accepted = await submitAddRequest(intent.url, intent.position || "tail", {
      requesterName: intent.requesterName || selectedRequesterName(),
      allowRepeat: Boolean(intent.allowRepeat),
      selectedVideoPage,
      selectedAudioPages,
    });
    if (!accepted && source === "gatcha") {
      setRequestActionMessage(t("error.requestFailed"), true);
      return;
    }
    closeBindingModal({ restoreFocus: source !== "gatcha" });
    if (intent.originatedFromDetail) {
      if (typeof searchDetailController !== "undefined") searchDetailController?.close({ immediate: true });
    }
    if (source !== "gatcha" && !intent.preserveInput) {
      elements.urlInput.value = "";
    }
    if (source === "gatcha") {
      setGatchaMessage(t("gatcha.nozomi"));
      clearAcceptedGatchaCandidate();
    }
    const message = intent.position === "next" ? t("binding.addedNext") : t("binding.addedTail");
    setRequestActionMessage(message);
    render();
  } catch (error) {
    if (error.code === "manual_binding_required") {
      openBindingModal(
        {
          url: intent.url,
          position: intent.position || "tail",
          requesterName: intent.requesterName || selectedRequesterName(),
          preserveInput: intent.preserveInput,
          allowRepeat: intent.allowRepeat,
          originatedFromDetail: Boolean(intent.originatedFromDetail),
          source,
          title: intent.title,
        },
        error.payload?.binding,
      );
      return;
    }
    if (error.code === "duplicate_session_request") {
      const point = anchorPointForEvent({}, elements.addForm);
      closeBindingModal();
      openConfirm({
        type: "duplicate-add",
        url: intent.url,
        position: intent.position || "tail",
        requesterName: intent.requesterName || selectedRequesterName(),
        preserveInput: intent.preserveInput,
        originatedFromDetail: Boolean(intent.originatedFromDetail),
        source,
        selectedVideoPage,
        selectedAudioPages,
        message: duplicateConfirmMessage(
          error.payload?.duplicate_item,
          error.payload?.session_entry,
          error.payload?.active_item,
        ),
        x: point.x,
        y: point.y,
      });
      return;
    }
    setRequestActionMessage(error.message, true);
  } finally {
    if (button) {
      button.disabled = false;
      button.removeAttribute("aria-busy");
      button.textContent = originalText;
    }
  }
}

async function handleAdd(position, anchorPoint) {
  const url = elements.urlInput.value.trim();
  if (!url) {
    setFormMessage(t("request.urlRequired"), true);
    return;
  }
  const requesterName = validatedRequesterNameForAdd();
  if (!requesterName) {
    return;
  }

  const button = position === "next"
    ? elements.queueNextButton
    : elements.addForm?.querySelector('button[type="submit"]');
  let originalText = "";
  if (button) {
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
    originalText = button.textContent;
    button.textContent = t("search.adding") || "添加中...";
  }

  setFormMessage(t("request.parsing"));
  try {
    await submitAddRequest(url, position, { requesterName });
    elements.urlInput.value = "";
    setFormMessage(position === "next" ? t("request.addedNext") : t("request.addedTail"));
    render();
  } catch (error) {
    if (error.code === "manual_binding_required") {
      openBindingModal(
        {
          url,
          position,
          requesterName,
          preserveInput: true,
        },
        error.payload?.binding,
      );
      return;
    }
    if (error.code === "duplicate_session_request") {
      openConfirm({
        type: "duplicate-add",
        url,
        position,
        requesterName,
        preserveInput: true,
        message: duplicateConfirmMessage(
          error.payload?.duplicate_item,
          error.payload?.session_entry,
          error.payload?.active_item,
        ),
        x: anchorPoint?.x ?? anchorPointForEvent({}, elements.addForm).x,
        y: anchorPoint?.y ?? anchorPointForEvent({}, elements.addForm).y,
      });
      setFormMessage(t("request.duplicateHint"));
      return;
    }
    setFormMessage("");
    setAppMessage(error.message, true);
  } finally {
    if (button) {
      button.disabled = false;
      button.removeAttribute("aria-busy");
      button.textContent = originalText;
    }
  }
}

async function handleAddByUrl(
  url,
  position,
  anchorPoint,
  source = "search",
  { originatedFromDetail = false } = {},
) {
  const requesterName = validatedRequesterNameForAdd();
  if (!requesterName) {
    return false;
  }
  const isHistory = source === "history";
  setRequestActionMessage(isHistory ? t("history.addingFromHistory") : t("request.parsing"));
  try {
    await submitAddRequest(url, position, { requesterName });
    const message = isHistory
      ? (position === "next" ? t("history.addedNext") : t("history.addedTail"))
      : (position === "next" ? t("request.addedNext") : t("request.addedTail"));
    setRequestActionMessage(message);
    if (originatedFromDetail) {
      if (typeof searchDetailController !== "undefined") searchDetailController?.close({ immediate: true });
    }
    render();
    return true;
  } catch (error) {
    if (error.code === "manual_binding_required") {
      openBindingModal(
        {
          url,
          position,
          requesterName,
          preserveInput: false,
          originatedFromDetail: Boolean(originatedFromDetail),
          source,
        },
        error.payload?.binding,
      );
      return false;
    }
    if (error.code === "duplicate_session_request") {
      openConfirm({
        type: "duplicate-add",
        url,
        position,
        requesterName,
        preserveInput: false,
        originatedFromDetail: Boolean(originatedFromDetail),
        source,
        message: duplicateConfirmMessage(
          error.payload?.duplicate_item,
          error.payload?.session_entry,
          error.payload?.active_item,
        ),
        x: anchorPoint?.x ?? anchorPointForEvent({}, isHistory ? elements.historyList : elements.addForm).x,
        y: anchorPoint?.y ?? anchorPointForEvent({}, isHistory ? elements.historyList : elements.addForm).y,
      });
      setRequestActionMessage(t("request.duplicateHint"));
      return false;
    }
    setRequestActionMessage(error.message, true);
    return false;
  }
}

async function discardBackup() {
  try {
    await apiPostStateSnapshot("/api/backup/discard");
    dismissBackupBanner();
    closeConfirm();
    setAppMessage(t("backup.cleared"));
    render();
  } catch (error) {
    setAppMessage(error.message, true);
  }
}

async function continuePreviousSession() {
  try {
    await apiPostStateSnapshot("/api/session/continue-previous");
    state.previousSessionPromptEligible = false;
    dismissBackupBanner();
    setAppMessage(t("backup.previousSessionContinued"));
    render();
  } catch (error) {
    const message = String(error.message || "").trim() === "没有可继续的上一场记录"
      ? t("backup.previousSessionUnavailable")
      : error.message;
    setAppMessage(message, true);
  }
}

async function clearPlaylist(queueVersion) {
  try {
    await apiPostStateSnapshot("/api/playlist/clear", queueVersion ? { expected_queue_version: queueVersion } : {});
    closeConfirm();
    setAppMessage(t("list.cleared"));
    render();
  } catch (error) {
    setAppMessage(error.message, true);
  }
}

async function clearHistory() {
  try {
    await apiPostStateSnapshot("/api/history/clear");
    closeConfirm();
    setAppMessage(t("history.cleared"));
    render();
  } catch (error) {
    setAppMessage(error.message, true);
  }
}

function filenameFromContentDisposition(header, fallback) {
  const value = String(header || "");
  const utf8Match = value.match(/filename\*=UTF-8''([^;]+)/i);
  if (utf8Match) {
    try {
      return decodeURIComponent(utf8Match[1]);
    } catch {
      return fallback;
    }
  }
  const quotedMatch = value.match(/filename="([^"]+)"/i);
  if (quotedMatch) {
    return quotedMatch[1];
  }
  const plainMatch = value.match(/filename=([^;]+)/i);
  return plainMatch ? plainMatch[1].trim() : fallback;
}

function normalizedHistoryExportSource(source) {
  const val = String(source || "").trim();
  if (val.toLowerCase() === "history") {
    return "history";
  }
  if (val.toLowerCase().startsWith("played-") && val.toLowerCase().endsWith(".json")) {
    return val;
  }
  return "played";
}

function historyExportSourceLabel(source) {
  const normalized = normalizedHistoryExportSource(source);
  if (elements.confirmSource) {
    const opt = [...elements.confirmSource.options].find((o) => o.value === normalized);
    if (opt) {
      const parent = opt.parentElement;
      if (parent && parent.tagName.toLowerCase() === "optgroup") {
        return `${parent.label} ${opt.textContent}`;
      }
      return opt.textContent;
    }
  }
  return normalized === "history" ? t("history.allSource") : t("history.playedSource");
}

function selectedConfirmHistoryExportSource(intent) {
  return normalizedHistoryExportSource(elements.confirmSource?.value || intent?.source);
}

function normalizedHistoryExportPageSize(pageSize) {
  const normalizedPageSize = Number.parseInt(String(pageSize || "200"), 10);
  return [200, 150, 100, 80, 60, 50].includes(normalizedPageSize) ? normalizedPageSize : 200;
}

function selectedConfirmHistoryExportPageSize(intent) {
  return normalizedHistoryExportPageSize(elements.confirmPageSize?.value || intent?.pageSize);
}

function updateConfirmHistoryExportSource() {
  if (state.confirmIntent?.type !== "export-history") {
    return;
  }
  state.confirmIntent.source = selectedConfirmHistoryExportSource(state.confirmIntent);
  state.confirmPopoverRenderSignature = "";
}

function updateConfirmHistoryExportPageSize() {
  if (state.confirmIntent?.type !== "export-history") {
    return;
  }
  state.confirmIntent.pageSize = selectedConfirmHistoryExportPageSize(state.confirmIntent);
  state.confirmPopoverRenderSignature = "";
}

async function fetchPlayedSessions() {
  if (!elements.confirmSource) return false;
  try {
    const response = await fetchHostApi("/api/played-sessions", {
      headers: clientHeaders(),
    });
    if (!response.ok) {
      throw new Error(`HTTP error! status: ${response.status}`);
    }
    const res = await response.json();
    if (res && res.ok && Array.isArray(res.data)) {
      const currentVal = elements.confirmSource.value;
      elements.confirmSource.replaceChildren();

      // 1. 本场记录
      const playedOpt = document.createElement("option");
      playedOpt.value = "played";
      playedOpt.textContent = t("history.playedSource") || "本场记录";
      playedOpt.dataset.i18n = "history.playedSource";
      elements.confirmSource.appendChild(playedOpt);

      // 2. 全部历史
      const historyOpt = document.createElement("option");
      historyOpt.value = "history";
      historyOpt.textContent = t("history.allSource") || "全部历史";
      historyOpt.dataset.i18n = "history.allSource";
      elements.confirmSource.appendChild(historyOpt);

      // Native archives are bounded by AppState; keep every saved session selectable.
      const rawSessions = res.data;
      const displaySessions = document.documentElement?.dataset?.nativeHost === "true"
        ? rawSessions : rawSessions.slice(0, 10);

      // Helper to parse filename as fallback if backend returns old model
      const parseSessionId = (id) => {
        let stem = id || "";
        if (stem.startsWith("played-")) {
          stem = stem.substring(7);
        }
        if (stem.endsWith(".json")) {
          stem = stem.substring(0, stem.length - 5);
        }
        const parts = stem.split("_");
        if (parts.length === 2) {
          const dateParts = parts[0].split("-");
          const timeParts = parts[1].split("-");
          if (dateParts.length === 3 && timeParts.length >= 2) {
            const year = parseInt(dateParts[0], 10);
            const month = parseInt(dateParts[1], 10);
            const day = parseInt(dateParts[2], 10);
            const hour = parseInt(timeParts[0], 10);
            const minute = parseInt(timeParts[1], 10);
            if (!isNaN(year) && !isNaN(month) && !isNaN(day) && !isNaN(hour) && !isNaN(minute)) {
              return { year, month, day, hour, minute };
            }
          }
        }
        return null;
      };

      // Group displaySessions by year and month
      const groups = [];
      displaySessions.forEach(session => {
        if (Number.isFinite(session.started_at) && session.started_at > 0) {
          const date = new Date(session.started_at * 1000);
          session = { ...session, year: date.getFullYear(), month: date.getMonth() + 1,
            day: date.getDate(), hour: date.getHours(), minute: date.getMinutes() };
        }
        const parsed = (session.year > 0 && session.month > 0)
          ? session
          : (parseSessionId(session.id) || { year: 0, month: 0, day: 0, hour: 0, minute: 0 });

        let groupLabel = "";
        if (parsed.year > 0 && parsed.month > 0) {
          const lang = state.language || "zh";
          if (lang === "en") {
            const monthNames = [
              "January", "February", "March", "April", "May", "June",
              "July", "August", "September", "October", "November", "December"
            ];
            groupLabel = `${monthNames[parsed.month - 1]} ${parsed.year}`;
          } else {
            groupLabel = `${parsed.year} 年 ${parsed.month} 月`;
          }
        } else {
          groupLabel = t("history.otherSessions") || "其他场次";
        }

        let group = groups.find(g => g.label === groupLabel);
        if (!group) {
          group = { label: groupLabel, options: [] };
          groups.push(group);
        }

        // Format day and time: "x日 xx:xx" or "Day x, xx:xx"
        let optionText = "";
        if (parsed.day > 0) {
          const lang = state.language || "zh";
          const paddedHour = String(parsed.hour).padStart(2, "0");
          const paddedMinute = String(parsed.minute).padStart(2, "0");
          if (lang === "en") {
            optionText = `Day ${parsed.day}, ${paddedHour}:${paddedMinute}`;
          } else {
            optionText = `${parsed.day} 日 ${paddedHour}:${paddedMinute}`;
          }
        } else {
          optionText = session.id;
        }

        group.options.push({ value: session.id, text: optionText });
      });

      // Append groups to select element
      groups.forEach(group => {
        const optGroup = document.createElement("optgroup");
        optGroup.label = group.label;
        group.options.forEach(optData => {
          const opt = document.createElement("option");
          opt.value = optData.value;
          opt.textContent = optData.text;
          optGroup.appendChild(opt);
        });
        elements.confirmSource.appendChild(optGroup);
      });

      // 4. (仅显示最近 10 场) note
      if (rawSessions.length > 10) {
        const noteOpt = document.createElement("option");
        noteOpt.disabled = true;
        noteOpt.textContent = t("history.onlyRecentTen") || "（仅显示最近 10 场）";
        noteOpt.dataset.i18n = "history.onlyRecentTen";
        elements.confirmSource.appendChild(noteOpt);
      }

      if ([...elements.confirmSource.options].some(opt => opt.value === currentVal)) {
        elements.confirmSource.value = currentVal;
      }
      return true;
    }
  } catch (error) {
    console.error("加载场次列表失败:", error);
  }
  return false;
}

async function loadPlayedSessions() {
  if (state.playedSessionsLoaded) {
    return true;
  }
  if (state.playedSessionsLoadPromise) {
    return state.playedSessionsLoadPromise;
  }
  const request = fetchPlayedSessions();
  state.playedSessionsLoadPromise = request;
  try {
    const loaded = await request;
    state.playedSessionsLoaded = Boolean(loaded);
    return state.playedSessionsLoaded;
  } finally {
    if (state.playedSessionsLoadPromise === request) {
      state.playedSessionsLoadPromise = null;
    }
  }
}

async function downloadHistoryExport(format, source = "played", pageSize = 200) {
  const normalizedFormat = String(format || "").trim().toLowerCase();
  const normalizedSource = normalizedHistoryExportSource(source);
  const normalizedPageSize = normalizedHistoryExportPageSize(pageSize);
  if (!["csv", "image"].includes(normalizedFormat)) {
    return;
  }
  if (document.documentElement?.dataset?.nativeHost === "true" && document.documentElement?.dataset?.hostPlatform !== "desktop") {
    if (document.documentElement.dataset.hostPlatform === "ios") {
      if (!window.BilikaraIosPlatform?.saveHistory) throw new Error(t("history.exportFailed"));
      try { return await window.BilikaraIosPlatform.saveHistory(normalizedFormat, normalizedSource, normalizedPageSize); }
      catch (error) {
        if (/^ios_/.test(error?.message || "")) throw new Error(t("history.exportFailed"));
        throw error;
      }
    }
    if (!window.BilikaraAndroidExport) throw new Error("Android 系统保存功能不可用，请更新系统 WebView 后重试");
    return window.BilikaraAndroidExport.saveHistory(normalizedFormat, normalizedSource, normalizedPageSize);
  }
  const params = new URLSearchParams({
    format: normalizedFormat,
    source: normalizedSource,
    page_size: String(normalizedPageSize),
  });
  const exportUrl = `/api/playlist/export?${params.toString()}`;
  const tauriStatus = await saveTauriBackendDownload(exportUrl);
  if (tauriStatus !== null) {
    return tauriStatus === "saved";
  }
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
    surface: "host",
    format: normalizedFormat,
    source: normalizedSource,
    pageSize: normalizedPageSize,
  });
}

async function exportHistory(format, source = "played", pageSize = 200) {
  return historyExportGuard.run(async () => {
    const normalizedSource = normalizedHistoryExportSource(source);
    const normalizedPageSize = normalizedHistoryExportPageSize(pageSize);
    const sourceLabel = historyExportSourceLabel(normalizedSource);
    try {
      const saved = await downloadHistoryExport(format, normalizedSource, normalizedPageSize);
      if (!saved) {
        return;
      }
      closeConfirm();
      setAppMessage(format === "csv"
        ? t("history.csvDownloadStarted", { source: sourceLabel })
        : t("history.imageDownloadStarted", { source: sourceLabel }));
    } catch (error) {
      setAppMessage(
        window.BilikaraExportDownload.normalizedErrorMessage(error, t("history.exportFailed")),
        true,
      );
    }
  });
}

function diagnosticBrowserInfo() {
  const userAgentData = navigator.userAgentData;
  const brands = Array.isArray(userAgentData?.brands)
    ? userAgentData.brands.map((item) => ({
      brand: String(item?.brand || ""),
      version: String(item?.version || ""),
    }))
    : [];
  return {
    recent_errors: state.recentDiagnosticErrors.slice(),
    user_agent: String(navigator.userAgent || ""),
    platform: String(userAgentData?.platform || navigator.platform || ""),
    mobile: Boolean(userAgentData?.mobile),
    brands,
    playback: diagnosticPlayerInfo(),
    playback_performance: {
      schema_version:1, frozen:state.stageLayoutFrozen, recording:Boolean(state.performanceRecording),
      media_output:window.BilikaraPerformanceRecording.mediaOutput(state.data?.media_output),
      sample:state.performanceRecording?.snapshot() || state.lastPerformanceRecording,
    },
    browse_layout: window.BilikaraResultPager?.diagnostics?.() || [],
    volume_controls: window.BilikaraVolumeControl?.getDiagnostics?.() || [],
  };
}

function diagnosticPlayerInfo() {
  const session = state.hostPlaybackSession;
  const video = session?.video;
  const audio = session?.audio;
  const toggle = document.querySelector('.volume-adjust-popover [data-auto-switch]');
  return {
    phase: String(session?.phase || 'none'),
    playback_generation: Number(session?.playbackGeneration || 0),
    trace: (state.playbackTrace || []).map(entry => ({...entry})),
    last_applied_control_seq: Number(state.lastAppliedPlayerControlSeq || 0),
    pending_control_seq: Number(state.data?.player_control_command?.seq || 0),
    state_poll_in_flight: Boolean(state.statePollInFlight),
    native_http: state.hostHttpTransport ? {...state.hostHttpTransport} : {kind:"web"},
    native_output:state.nativeOutputPreview?.diagnostics()||null,
    has_valid_state_response: Boolean(state.hasValidStateResponse),
    ready_committed: Boolean(session?.readyCommitted),
    current_pair: Boolean(session && isCurrentHostPlaybackSession(session, video, audio)),
    should_play: Boolean(state.localShouldBePlaying),
    seeking: Boolean(session?.seekSettling),
    video_time: Number(video?.currentTime || 0), audio_time: Number(audio?.currentTime || 0),
    video_rate: Number(video?.playbackRate || 1), audio_rate: Number(audio?.playbackRate || 1),
    video_paused: !video || video.paused, audio_paused: !audio || audio.paused,
    native_api: typeof window.__TAURI__?.core?.invoke === 'function',
    native_window_api: typeof window.__TAURI__?.window?.getCurrentWindow === 'function',
    chrome_platform: document.documentElement?.dataset?.tauriPlatform || 'browser',
    page_hidden: document.hidden,
    volume_dialog_open: Boolean(toggle?.closest('dialog')?.open),
    automatic_disabled: Boolean(toggle?.disabled), automatic_checked: Boolean(toggle?.checked),
  };
}

function internetRemoteDiagnosticsSnapshot() {
  const diagnostics = window.BilikaraInternetRemoteDiagnostics;
  return diagnostics && typeof diagnostics.getSnapshot === "function"
    ? diagnostics.getSnapshot()
    : [];
}

function setDiagnosticsBusy(busy) {
  state.diagnosticsBusy = Boolean(busy);
  if (elements.diagnosticCopyButton) {
    elements.diagnosticCopyButton.disabled = state.diagnosticsBusy;
  }
  if (elements.diagnosticPackageButton) {
    elements.diagnosticPackageButton.disabled = state.diagnosticsBusy;
    if (state.diagnosticsBusy) elements.diagnosticPackageButton.setAttribute("aria-busy", "true");
    else elements.diagnosticPackageButton.removeAttribute("aria-busy");
  }
}

async function diagnosticResponse(path) {
  const exportDiagnostics = window.BilikaraExportDownload?.getExportDiagnosticsSnapshot
    ? window.BilikaraExportDownload.getExportDiagnosticsSnapshot()
    : [];
  const response = await fetchHostApi(path, {
    method: "POST",
    credentials: "same-origin",
    headers: clientHeaders({ "Content-Type": "application/json" }),
    body: JSON.stringify({
      browser: diagnosticBrowserInfo(),
      native_environment: await globalThis.BilikaraAndroidPlatform?.environment?.().catch(() => ({})),
      export_diagnostics: exportDiagnostics,
      internet_remote_diagnostics: internetRemoteDiagnosticsSnapshot(),
    }),
  });
  if (!response.ok) {
    let message = t("service.diagnosticsFailed");
    try {
      const payload = await response.json();
      message = payload.error || message;
    } catch {
      // Keep the generic message for non-JSON failures.
    }
    throw new Error(message);
  }
  return response;
}

async function generateDiagnosticsMarkdown() {
  await (globalThis.BilikaraNativePresentation || globalThis.BilikaraAndroidPresentation)?.refreshDiagnostics().catch(() => {});
  const response = await diagnosticResponse("/api/diagnostics/markdown");
  const payload = await response.json();
  return typeof payload?.data?.markdown === "string"
    ? payload.data.markdown + (globalThis.BilikaraHostLayout?.diagnosticsMarkdown?.() || "")
    : "";
}

function diagnosticsCopyController() {
  if (!state.diagnosticsCopyController) {
    const helper = window.BilikaraDiagnosticsCopy;
    if (!helper || typeof helper.createRetryController !== "function"
      || typeof helper.copyText !== "function") {
      throw new Error(t("service.diagnosticsFailed"));
    }
    state.diagnosticsCopyController = helper.createRetryController({
      generate: generateDiagnosticsMarkdown,
      copyText: (markdown) => helper.copyText(markdown, {
        fallbackMessage: t("service.diagnosticsFailed"),
      }),
      invalidMessage: t("service.diagnosticsFailed"),
    });
  }
  return state.diagnosticsCopyController;
}

async function exportAndroidDiagnostics(button, format) {
  if (state.diagnosticsBusy || button.disabled) return;
  const buttons = [elements.diagnosticCopyButton, elements.diagnosticTextButton, elements.diagnosticPackageButton];
  const disabled = buttons.map(control => control.disabled);
  const label = button.querySelector("[data-i18n]");
  const originalKey = label.dataset.i18n;
  state.diagnosticsBusy = true;
  try {
    buttons.forEach(control => { control.disabled = true; });
    button.setAttribute("aria-busy", "true");
    label.dataset.i18n = "service.preparingDiagnostics";
    label.textContent = t(label.dataset.i18n);
    const response = await diagnosticResponse("/api/diagnostics/prepare");
    const {data} = await response.json();
    const bridge = window.BilikaraAndroidPlatform;
    if (format === "copy") {
      await bridge.copyDiagnostics(data.token);
      setAppMessage(t("service.diagnosticsCopied"));
    } else {
      label.dataset.i18n = "service.sharingDiagnostics";
      label.textContent = t(label.dataset.i18n);
      await bridge.shareDiagnostics(data.token, format);
      setAppMessage(t("service.diagnosticsShared"));
    }
  } catch (error) {
    const key = error.code === "diagnostics_clipboard_too_large"
      ? "service.diagnosticsTooLargeForClipboard" : "service.diagnosticsExportFailed";
    setAppMessage(t(key), true, key, error.code);
  } finally {
    state.diagnosticsBusy = false;
    buttons.forEach((control, index) => { control.disabled = disabled[index]; });
    button.removeAttribute("aria-busy");
    label.dataset.i18n = originalKey;
    label.textContent = t(originalKey);
  }
}

async function setupDiagnosticsButtons() {
  const root = document.documentElement;
  elements.diagnosticCopyButton?.addEventListener("click", copyDiagnosticsMarkdown);
  if (root.dataset.nativeHost !== "true" || root.dataset.hostPlatform !== "android") {
    elements.diagnosticPackageButton?.addEventListener("click", downloadDiagnosticsPackage);
    return;
  }
  await refreshAndroidDiagnosticsSupport();
}

async function refreshAndroidDiagnosticsSupport() {
  const {dataset} = document.documentElement;
  const bridge = window.BilikaraAndroidPlatform;
  if (dataset.nativeHost !== "true" || dataset.hostPlatform !== "android" || dataset.diagnosticsExport === "true"
    || !bridge?.shareDiagnostics || !bridge.copyDiagnostics || !bridge.environment) return;
  try {
    if ((await bridge.environment())?.diagnostics_export !== true) return;
  } catch {
    return; // Keep the existing copy action until a subsequent Settings visit.
  }
  // Startup and navigation can finish their capability probes in either order.
  if (dataset.diagnosticsExport === "true") return;
  elements.diagnosticCopyButton.removeEventListener("click", copyDiagnosticsMarkdown);
  const packageButton = elements.diagnosticPackageButton;
  const label = packageButton.querySelector("[data-i18n]");
  label.dataset.i18n = "service.shareDiagnosticsPackage";
  label.textContent = t(label.dataset.i18n);
  const hint = document.getElementById("cache-advanced-diagnostics-info");
  hint.dataset.i18n = "service.androidDiagnosticsHint";
  hint.textContent = t(hint.dataset.i18n);
  packageButton.classList.add("settings-tool-button");
  elements.diagnosticTextButton.hidden = false;
  for (const [button, format] of [[packageButton, "zip"], [elements.diagnosticTextButton, "txt"], [elements.diagnosticCopyButton, "copy"]]) {
    button.addEventListener("click", () => exportAndroidDiagnostics(button, format));
  }
  dataset.diagnosticsExport = "true";
}

async function copyDiagnosticsMarkdown() {
  if (state.diagnosticsBusy) {
    return;
  }
  setDiagnosticsBusy(true);
  try {
    const controller = diagnosticsCopyController();
    setAppMessage(controller.hasPendingMarkdown()
      ? t("service.diagnosticsReadyToCopy")
      : t("service.diagnosticsGenerating"));
    const result = await controller.copy();
    if (result.status === "copied") {
      setAppMessage(t("service.diagnosticsCopied"));
    } else {
      setAppMessage(t("service.diagnosticsReadyToCopy"), true);
    }
  } catch (error) {
    setAppMessage(
      window.BilikaraExportDownload.normalizedErrorMessage(
        error,
        t("service.diagnosticsFailed"),
      ),
      true,
    );
  } finally {
    setDiagnosticsBusy(false);
  }
}

async function downloadDiagnosticsPackage() {
  if (state.diagnosticsBusy) {
    return;
  }
  setDiagnosticsBusy(true);
  setAppMessage(t("service.diagnosticsGenerating"));
  try {
    const exportDiagnostics = window.BilikaraExportDownload?.getExportDiagnosticsSnapshot
      ? window.BilikaraExportDownload.getExportDiagnosticsSnapshot()
      : [];
    const tauriStatus = await saveTauriBackendDownload(
      "/api/diagnostics/package",
      JSON.stringify({
        browser: diagnosticBrowserInfo(),
        export_diagnostics: exportDiagnostics,
        internet_remote_diagnostics: internetRemoteDiagnosticsSnapshot(),
      }),
      t("service.diagnosticsFailed"),
      { format: "zip", source: "diagnostics", surface: "host" },
    );
    if (tauriStatus !== null) {
      if (tauriStatus === "saved") {
        setAppMessage(t("service.diagnosticsDownloaded"));
      } else {
        setAppMessage("");
      }
      return;
    }
    const response = await diagnosticResponse("/api/diagnostics/package");
    const blob = await response.blob();
    const filename = filenameFromContentDisposition(
      response.headers.get("Content-Disposition"),
      "bilikara-diagnostics.zip",
    );
    const downloadUrl = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = downloadUrl;
    link.download = filename;
    link.rel = "noopener";
    document.body.appendChild(link);
    link.click();
    link.remove();
    window.setTimeout(() => URL.revokeObjectURL(downloadUrl), 1000);
    setAppMessage(t("service.diagnosticsDownloaded"));
  } catch (error) {
    setAppMessage(
      window.BilikaraExportDownload.normalizedErrorMessage(
        error,
        t("service.diagnosticsFailed"),
      ),
      true,
    );
  } finally {
    setDiagnosticsBusy(false);
  }
}

// Mobile hosts end without the desktop exit cleanup: clear on request.
async function clearMediaCache() {
  try {
    await apiPostStateSnapshot("/api/cache/clear", {}, {
      onAccepted: () => {
        closeConfirm();
        setAppMessage(t("service.cacheCleared"));
        render();
      },
    });
  } catch (error) {
    setAppMessage(error.message, true);
  }
}

async function resetRuntimeData() {
  try {
    await apiPostStateSnapshot("/api/data/reset", {}, {
      onAccepted: () => {
        teardownMountedPlayer();
        disposeSharedAudioContext();
        closeConfirm();
        dismissBackupBanner();
        setAppMessage(t("service.dataCleared"));
        render();
      },
    });
  } catch (error) {
    setAppMessage(error.message, true);
  }
}

async function resetPlayerState() {
  try {
    await apiPostStateSnapshot("/api/player/reset", {}, {
      onAccepted: () => {
        teardownMountedPlayer();
        disposeSharedAudioContext();
        state.localPlayerVolume = 1;
        state.localPlayerMuted = false;
        state.playerSettingsEchoSuppressUntil = 0;
        state.volumeSaveSeq += 1;
        state.avOffsetSaving = false;
        persistLocalVolumePreferences();
        closeConfirm();
        render();
        setAppMessage(t("service.playerReset"));
      },
    });
  } catch (error) {
    setAppMessage(error.message, true);
  }
}

async function requestAppUpdateCheck({ automatic = false, force = false } = {}) {
  const includePreview = Boolean(state.updatePreviewEnabled);
  const channel = includePreview ? "preview" : "stable";
  if (automatic) {
    if (
      !state.updateAutomaticEnabled
      || (!force && state.updateAutomaticAttemptedChannels.has(channel))
    ) {
      return false;
    }
  }
  if (state.updateCheckRequestInFlight) {
    if (automatic) state.startupUpdateCheckScheduled = false;
    return false;
  }
  const currentUpdate = appUpdateStatus();
  if (isAppUpdateBusy(currentUpdate)) {
    if (automatic) state.startupUpdateCheckScheduled = false;
    return false;
  }

  if (automatic) state.updateAutomaticAttemptedChannels.add(channel);
  state.updateCheckRequestInFlight = true;
  if (!automatic) {
    state.updateManualVisibleChannel = "";
    state.manualUpdateCheck = {
      includePreview,
      startedAt: Number(currentUpdate?.updated_at || 0),
    };
  }
  renderUpdatePreviewControl();
  try {
    await apiPost("/api/app/update/check", {
      include_preview: includePreview,
      native_environment: await globalThis.BilikaraHostUpdates?.environment(),
    }, { timeoutMs: appUpdateCheckTimeoutMs });
    return true;
  } catch (error) {
    if (automatic && error?.code === "update_busy") {
      state.updateAutomaticAttemptedChannels.delete(channel);
      state.startupUpdateCheckScheduled = false;
    }
    if (!automatic) {
      state.manualUpdateCheck = null;
      setAppMessage(error?.message || t("service.updateFailed"), true);
    }
    return false;
  } finally {
    state.updateCheckRequestInFlight = false;
    renderUpdatePreviewControl();
  }
}

function scheduleStartupAppUpdateCheck() {
  if (state.data?.capabilities?.app_update === false) return false;
  if (state.startupUpdateCheckScheduled || !state.hasValidStateResponse) {
    return false;
  }
  if (state.updateCheckRequestInFlight || isAppUpdateBusy()) return false;
  state.startupUpdateCheckScheduled = true;
  if (!state.updateAutomaticEnabled) {
    return false;
  }
  requestAppUpdateCheck({ automatic: true }).catch(() => {});
  return true;
}

async function installAppUpdate(includePreview = false) {
  if (state.updateInstallRequestInFlight || isAppUpdateBusy()) return;
  state.updateInstallRequestInFlight = true;
  renderUpdatePreviewControl();
  closeConfirm();
  try {
    const updateStatus = globalThis.BilikaraHostUpdates
      ? await globalThis.BilikaraHostUpdates.install(Boolean(includePreview))
      : await apiPost("/api/app/update/install", { include_preview: Boolean(includePreview) });
    if (state.data) state.data.app_update = updateStatus;
    closeConfirm();
    renderUpdatePreviewControl();
    const stateValue = String(updateStatus?.state || "");
    setAppMessage(
      updateStatus?.message || t("service.updateStarting"),
      stateValue === "failed" || stateValue === "unsupported",
    );
  } catch (error) {
    setAppMessage(error?.message || t("service.updateFailed"), true);
  } finally {
    state.updateInstallRequestInFlight = false;
    renderUpdatePreviewControl();
  }
}

async function checkAppUpdate(event) {
  if (state.updateCheckRequestInFlight || isAppUpdateBusy()) {
    return;
  }
  const update = appUpdateStatus();
  if (!shouldPresentCurrentChannelUpdate(update)) {
    await requestAppUpdateCheck({ automatic: false });
    return;
  }

  if (!update?.auto_update_supported) {
    if (globalThis.BilikaraHostUpdates?.manualRelease === false) {
      setAppMessage(update.message || "当前测试包暂不支持正式签名包覆盖更新。");
      return;
    }
    const releaseUrl = safeHttpUrl(update?.release_url);
    if (releaseUrl) {
      openExternalUrl(releaseUrl);
      setAppMessage(t("service.openedReleases"));
    } else {
      setAppMessage(t("service.updateReleaseUrlInvalid"), true);
    }
    return;
  }

  const button = elements.updateCheckButton;
  const point = anchorPointForEvent(event, button || elements.cacheSettings);
  openConfirm({
    type: "install-app-update",
    includePreview: Boolean(update.include_preview),
    releaseUrl: update.release_url,
    // Host status messages are not translated; the prompt uses the UI language.
    message: t("service.installUpdatePrompt", {
      message: t(globalThis.BilikaraHostUpdates?.manualRelease
        ? "service.desktopUpdateFound"
        : "service.updateFoundPrompt"),
    }),
    primaryLabel: t("service.update"),
    ...point,
    anchorElementId: button?.id || "update-check-button",
    anchorAlign: "end",
    anchorGap: 8,
  });
}


async function addSessionUser() {
  const button = elements.sessionUserForm.querySelector('[type="submit"]');
  if (button.disabled) return;
  const draft = elements.sessionUserInput.value;
  const name = String(draft || "").trim();
  if (!name || Array.from(name).length > 24) {
    setAppMessage(t(name ? "session.nameLength" : "session.nameRequired"), true);
    return;
  }
  button.disabled = true; button.setAttribute("aria-busy", "true");
  const originalText = button.textContent;
  button.textContent = t("remoteIdentity.saving");
  try {
    await apiPostStateSnapshot("/api/session-users/add", { name });
    if (elements.sessionUserInput.value === draft) elements.sessionUserInput.value = "";
    setAppMessage(t("session.added", { name }));
    render();
  } catch (error) {
    setAppMessage(error.message, true);
  } finally {
    button.disabled = false; button.removeAttribute("aria-busy"); button.textContent = originalText;
  }
}


async function advanceLocalPlayerNow({
  showTransition = true,
  session = null,
  expectedPlaybackGeneration: issuedPlaybackGeneration = null,
  expectedQueueVersion = null,
} = {}) {
  if (
    session
    && !isCurrentHostPlaybackSession(session, session.video, session.audio)
  ) {
    return false;
  }
  if (state.localAdvanceInFlight) {
    return false;
  }
  const expectedPlaybackGeneration = issuedPlaybackGeneration
    ?? session?.playbackGeneration
    ?? state.data?.playback_generation;
  if (
    !isSafeHostSnapshotInteger(expectedPlaybackGeneration, 1)
    || (
      issuedPlaybackGeneration !== null
      && state.data?.playback_generation !== expectedPlaybackGeneration
    )
  ) {
    return false;
  }
  const shouldResumeOnFailure = state.localShouldBePlaying;
  const nextItemId = String(queuedNextItem()?.id || "");
  const delaySeconds = manualTransitionOverlaySeconds(state.data);
  clearLocalAdvanceDelay({ hideOverlay: !showTransition });
  state.pendingSongTransitionOverlayData = null;
  state.pendingSongTransitionGeneration = 0;
  const transitionGeneration = (
    showTransition && delaySeconds > 0 && nextItemId
      ? registerManualTransitionHold(nextItemId)
      : 0
  );
  const localAdvanceOwnershipToken = state.localAdvanceDelayToken;
  const releaseOwnedLocalAdvance = () => {
    const ownsLocalAdvance = Boolean(
      state.localAdvanceDelayToken === localAdvanceOwnershipToken
      && !state.pendingSongTransitionOverlayData
      && state.pendingSongTransitionGeneration === 0
      && (
        transitionGeneration > 0
          ? transitionGeneration === state.manualTransitionHoldGeneration
          : state.manualTransitionHoldGeneration === 0
      )
    );
    if (!ownsLocalAdvance) {
      return false;
    }
    clearLocalAdvanceDelay({ resetInFlight: true });
    if (
      state.data?.playback_generation === expectedPlaybackGeneration
      && (
        !session
        || isCurrentHostPlaybackSession(session, session.video, session.audio)
      )
    ) {
      state.localShouldBePlaying = shouldResumeOnFailure;
      syncMountedLocalPlayer(true);
    }
    return true;
  };
  state.localAdvanceInFlight = true;
  try {
    const previousData = state.data;
    const outcome = await apiPostExactStateCommand("/api/player/next", {
      playback_generation: expectedPlaybackGeneration,
      // EOS binds the completed program, not a user-chosen waiting order.
      // Explicit manual/Remote Next passes its captured token through this path.
      expected_queue_version: expectedQueueVersion,
    });
    if (!outcome.commandApplied) {
      releaseOwnedLocalAdvance();
      return false;
    }
    if (!outcome.snapshotAccepted) {
      if (
        nextItemId
        && currentItemIdFromData(state.data) === nextItemId
        && state.data?.playback_generation > expectedPlaybackGeneration
      ) {
        if (showTransition && transitionGeneration) {
          maybeShowSongTransitionOverlay(previousData, state.data, {
            force: true,
            generation: transitionGeneration,
          });
        }
        render();
        return true;
      }
      releaseOwnedLocalAdvance();
      return false;
    }
    if (showTransition && transitionGeneration) {
      maybeShowSongTransitionOverlay(previousData, state.data, {
        force: true,
        generation: transitionGeneration,
      });
    }
    render();
    return true;
  } catch (error) {
    releaseOwnedLocalAdvance();
    setAppMessage(error.message, true);
    return false;
  } finally {
    if (!shouldHoldCurrentItemForTransition(state.data?.current_item)) {
      state.localAdvanceInFlight = false;
    }
  }
}

async function requestNextTrack(expectedPlaybackGeneration = null, expectedQueueVersion = null) {
  expectedQueueVersion = expectedQueueVersion ?? state.data?.queue_version ?? null;
  if(networkOutputOwnsPlayback()) {
    const item=state.data?.current_item;if(!item)return false;
    const next=await apiPost("/api/player/control",{action:"next-track",item_id:item.id,playback_generation:state.data.playback_generation,expected_queue_version:expectedQueueVersion ?? state.data.queue_version});
    if(acceptHostStateSnapshot(next))render();return true;
  }
  if (
    expectedPlaybackGeneration !== null
    && (
      !isSafeHostSnapshotInteger(expectedPlaybackGeneration, 1)
      || state.data?.playback_generation !== expectedPlaybackGeneration
    )
  ) {
    return false;
  }
  const session = state.hostPlaybackSession;
  const capturedSession = isCurrentHostPlaybackSession(
    session,
    session?.video,
    session?.audio,
  ) ? session : null;
  const advanced = await handleLocalPlaybackEnded(
    "manual-next",
    capturedSession,
    expectedPlaybackGeneration,
    expectedQueueVersion,
  );
  if (advanced) showPresentationOperationFeedback({ kind: "next", value: "" });
  return advanced;
}

async function handleLocalPlaybackEnded(
  reason = "media-ended",
  session = null,
  expectedPlaybackGeneration = null,
  expectedQueueVersion = null,
) {
  if (
    session
    && !isCurrentHostPlaybackSession(session, session.video, session.audio)
  ) {
    return false;
  }
  if (state.localAdvanceInFlight) {
    return false;
  }
  const delaySeconds = currentSongAdvanceDelaySeconds();
  if (delaySeconds <= 0 || !queuedNextItem()) {
    return advanceLocalPlayerNow({
      showTransition: false,
      session,
      expectedPlaybackGeneration,
      expectedQueueVersion,
    });
  }
  return advanceLocalPlayerNow({
    showTransition: true,
    session,
    expectedPlaybackGeneration,
    expectedQueueVersion,
  });
}

async function reorderPlaylist(itemId, index, queueVersion) {
  const accepted = await apiPostStateSnapshot("/api/playlist/reorder", { item_id: itemId, index, expected_queue_version: queueVersion });
  render();
  return accepted;
}

async function resortPlaylistByCycle() {
  await apiPostStateSnapshot("/api/playlist/resort");
  setAppMessage(t("list.resorted"));
  render();
}

async function setCacheLimit(maxCacheItems) {
  state.cacheLimitDraftValue = maxCacheItems;
  state.cacheLimitQueuedValue = maxCacheItems;
  renderCacheSlider(state.data?.cache_policy);
  if (state.cacheLimitSaving) {
    return;
  }

  const currentValue = Number(state.data?.cache_policy?.max_cache_items || 0);
  if (maxCacheItems === currentValue) {
    state.cacheLimitDraftValue = null;
    state.cacheLimitQueuedValue = null;
    renderCacheSlider(state.data?.cache_policy);
    return;
  }

  state.cacheLimitSaving = true;
  renderCacheSlider(state.data?.cache_policy);
  try {
    while (state.cacheLimitQueuedValue !== null) {
      const submittedValue = state.cacheLimitQueuedValue;
      state.cacheLimitQueuedValue = null;
      if (submittedValue === Number(state.data?.cache_policy?.max_cache_items || 0)) {
        if (state.cacheLimitDraftValue === submittedValue) {
          state.cacheLimitDraftValue = null;
        }
        continue;
      }

      const requestSequence = state.cacheLimitRequestSequence + 1;
      state.cacheLimitRequestSequence = requestSequence;
      state.cacheLimitActiveRequestSequence = requestSequence;
      state.cacheLimitSubmittedValue = submittedValue;
      let acknowledged = false;
      let requestError = null;
      try {
        await apiPostStateSnapshot(
          "/api/cache-policy",
          { max_cache_items: submittedValue },
          {
            onAccepted() {
              acknowledged = Number(
                state.data?.cache_policy?.max_cache_items || 0,
              ) === submittedValue;
            },
          },
        );
      } catch (error) {
        requestError = error;
      }
      if (state.cacheLimitActiveRequestSequence !== requestSequence) {
        continue;
      }
      if (state.cacheLimitDraftValue === submittedValue) {
        state.cacheLimitDraftValue = null;
      }
      if (state.cacheLimitQueuedValue === submittedValue) {
        state.cacheLimitQueuedValue = null;
      }
      state.cacheLimitSubmittedValue = null;
      state.cacheLimitActiveRequestSequence = 0;
      if (requestError) {
        setAppMessage(requestError.message, true);
      } else if (acknowledged) {
        setAppMessage(t("service.cacheLimitUpdated", { count: submittedValue }));
      }
      render();
    }
  } finally {
    state.cacheLimitSaving = false;
    state.cacheLimitSubmittedValue = null;
    state.cacheLimitActiveRequestSequence = 0;
    if (state.data) {
      renderCacheSlider(state.data.cache_policy);
    }
  }
}

let earMonitorHostSaving = false;
const earMonitorHostBoundControls = new WeakSet();
async function setEarMonitorHostEnabled(event) {
  const toggle = event.currentTarget;
  const committed = state.data?.player_settings?.ear_monitor_enabled !== false;
  if (earMonitorHostSaving || toggle.disabled) {
    toggle.checked = committed;
    return;
  }
  const originalDisabled = toggle.disabled;
  const enabled = !committed;
  earMonitorHostSaving = true;
  toggle.disabled = true;
  toggle.setAttribute("aria-busy", "true");
  renderEarMonitorHostSetting();
  try {
    await apiPostStateSnapshot("/api/ear-monitor/settings", { enabled });
  } catch (error) {
    setAppMessage(error.message, true);
  } finally {
    earMonitorHostSaving = false;
    toggle.disabled = originalDisabled;
    toggle.removeAttribute("aria-busy");
    renderEarMonitorHostSetting();
  }
}

function handleEarMonitorHostKeydown(event) {
  if (event.key !== "Enter" || event.repeat || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) {
    return;
  }
  event.preventDefault();
  setEarMonitorHostEnabled(event);
}

function renderEarMonitorHostSetting() {
  const group = document.getElementById("ear-monitor-host-settings");
  const toggle = document.getElementById("ear-monitor-host-toggle");
  if (!group || !toggle) return;
  group.hidden = state.data?.capabilities?.native_host !== true;
  if (!group.hidden && !earMonitorHostBoundControls.has(toggle)) {
    toggle.addEventListener("change", setEarMonitorHostEnabled);
    toggle.addEventListener("keydown", handleEarMonitorHostKeydown);
    earMonitorHostBoundControls.add(toggle);
  }
  const enabled = state.data?.player_settings?.ear_monitor_enabled !== false;
  toggle.checked = enabled;
  toggle.setAttribute("aria-checked", String(enabled));
  setTextContent(document.getElementById("ear-monitor-host-state"),
    t(earMonitorHostSaving ? "earMonitor.hostSaving" : enabled ? "earMonitor.hostOn" : "earMonitor.hostOff"));
}

async function setAdvanceDelay(delaySeconds) {
  state.advanceDelayDraftValue = delaySeconds;
  state.advanceDelayQueuedValue = delaySeconds;
  renderAdvanceDelaySlider(state.data?.player_settings);
  if (state.advanceDelaySaving) {
    return;
  }

  const currentValue = currentSongAdvanceDelaySeconds();
  if (delaySeconds === currentValue) {
    state.advanceDelayDraftValue = null;
    state.advanceDelayQueuedValue = null;
    renderAdvanceDelaySlider(state.data?.player_settings);
    return;
  }

  state.advanceDelaySaving = true;
  renderAdvanceDelaySlider(state.data?.player_settings);
  try {
    while (state.advanceDelayQueuedValue !== null) {
      const submittedValue = state.advanceDelayQueuedValue;
      state.advanceDelayQueuedValue = null;
      if (submittedValue === currentSongAdvanceDelaySeconds()) {
        if (state.advanceDelayDraftValue === submittedValue) {
          state.advanceDelayDraftValue = null;
        }
        continue;
      }

      const requestSequence = state.advanceDelayRequestSequence + 1;
      state.advanceDelayRequestSequence = requestSequence;
      state.advanceDelayActiveRequestSequence = requestSequence;
      state.advanceDelaySubmittedValue = submittedValue;
      let acknowledged = false;
      let requestError = null;
      try {
        await apiPostStateSnapshot(
          "/api/player/advance-delay",
          { delay_seconds: submittedValue },
          {
            onAccepted() {
              acknowledged = currentSongAdvanceDelaySeconds() === submittedValue;
            },
          },
        );
      } catch (error) {
        requestError = error;
      }
      if (state.advanceDelayActiveRequestSequence !== requestSequence) {
        continue;
      }
      if (state.advanceDelayDraftValue === submittedValue) {
        state.advanceDelayDraftValue = null;
      }
      if (state.advanceDelayQueuedValue === submittedValue) {
        state.advanceDelayQueuedValue = null;
      }
      state.advanceDelaySubmittedValue = null;
      state.advanceDelayActiveRequestSequence = 0;
      if (requestError) {
        setAppMessage(requestError.message, true);
      } else if (acknowledged) {
        setAppMessage(t("service.advanceDelayUpdated", { seconds: submittedValue }));
      }
      render();
    }
  } finally {
    state.advanceDelaySaving = false;
    state.advanceDelaySubmittedValue = null;
    state.advanceDelayActiveRequestSequence = 0;
    if (state.data) {
      renderAdvanceDelaySlider(state.data.player_settings);
    }
  }
}

function isDownkyiDownloadSource(downloadSource) {
  return String(downloadSource || "").trim().toLowerCase() === "downkyi";
}

function currentCacheDownloadSource() {
  return String(state.data?.cache_policy?.download_source || "native");
}

function restoreCacheDownloadSourceSelect() {
  if (elements.cacheDownloadSourceSelect) {
    elements.cacheDownloadSourceSelect.value = currentCacheDownloadSource();
  }
}

function aria2cPrepareConfirmMessage(status) {
  const path = String(status?.manual_path || status?.path || "tools/aria2c");
  const url = String(status?.install_url || "https://github.com/aria2/aria2/releases");
  if (status?.auto_prepare_supported) {
    return t("service.aria2cDownloadConfirm", { path });
  }
  return t("service.aria2cInstallRequired", { path, url });
}

async function setDownloadSourcePreference(downloadSource, selectedLabel) {
  if (!downloadSource || downloadSource === currentCacheDownloadSource()) {
    return;
  }

  if (isDownkyiDownloadSource(downloadSource)) {
    state.downloadSourcePreparing = true;
    renderCachePolicyControls(state.data?.cache_policy);
    let status = null;
    try {
      status = await apiPost("/api/cache-downloader/status", { download_source: downloadSource });
    } catch (error) {
      restoreCacheDownloadSourceSelect();
      setAppMessage(error.message, true);
      return;
    } finally {
      state.downloadSourcePreparing = false;
      if (state.data) {
        renderCachePolicyControls(state.data.cache_policy);
      }
    }

    if (!status?.ready) {
      if (status?.auto_prepare_supported) {
        await prepareDownloadSourceAndApply({
          type: "prepare-download-source",
          downloadSource,
          selectedLabel,
          canPrepare: true,
        });
        return;
      }
      restoreCacheDownloadSourceSelect();
      openConfirm({
        type: "prepare-download-source",
        downloadSource,
        selectedLabel,
        canPrepare: false,
        message: aria2cPrepareConfirmMessage(status),
        primaryLabel: t("common.confirm"),
        anchorElementId: "cache-download-source-select",
        anchorAlign: "end",
        anchorGap: 8,
      });
      return;
    }
  }

  await setCachePolicyPreference(
    { download_source: downloadSource },
    t("service.downloadSourceUpdated", { source: selectedLabel }),
  );
}

async function prepareDownloadSourceAndApply(intent) {
  const downloadSource = String(intent?.downloadSource || "").trim();
  if (!downloadSource) {
    closeConfirm();
    return;
  }
  if (!intent?.canPrepare) {
    closeConfirm();
    restoreCacheDownloadSourceSelect();
    setAppMessage(intent?.message || t("service.aria2cInstallRequired", { path: "tools/aria2c", url: "https://github.com/aria2/aria2/releases" }), true);
    return;
  }

  state.downloadSourcePreparing = true;
  renderCachePolicyControls(state.data?.cache_policy);
  setAppMessage(t("service.aria2cPreparing"));
  try {
    await apiPost("/api/cache-downloader/prepare", { download_source: downloadSource });
    await apiPostStateSnapshot("/api/cache-policy", { download_source: downloadSource });
    closeConfirm();
    setAppMessage(t("service.downloadSourceUpdated", { source: intent.selectedLabel || downloadSource }));
    render();
  } catch (error) {
    restoreCacheDownloadSourceSelect();
    setAppMessage(error.message, true);
  } finally {
    state.downloadSourcePreparing = false;
    if (state.data) {
      renderCachePolicyControls(state.data.cache_policy);
    }
  }
}

async function setCachePolicyPreference(payload, successMessage) {
  if (state.cachePolicySaving) {
    return;
  }
  state.cachePolicySaving = true;
  renderCachePolicyControls(state.data?.cache_policy);
  try {
    await apiPostStateSnapshot("/api/cache-policy", payload);
    setAppMessage(successMessage);
    render();
  } catch (error) {
    setAppMessage(error.message, true);
    render();
  } finally {
    state.cachePolicySaving = false;
    if (state.data) {
      renderCachePolicyControls(state.data.cache_policy);
    }
  }
}

async function setAvOffset(offsetMs) {
  const numeric = Number(offsetMs);
  if (!Number.isFinite(numeric)) {
    return;
  }
  await dispatchAvDelayAction({ type: "set_effective", effective_delay_ms: Math.round(numeric) });
}

function dispatchAvDelayAction(action) {
  // Adjust/reset/lock are ordered operations, not interchangeable tail values.
  // Keep every accepted action, including an input while an earlier one awaits.
  state.avOffsetPending = Number(state.avOffsetPending || 0) + 1;
  state.avOffsetSaving = true;
  const task = (state.avOffsetTask || Promise.resolve()).then(() => performAvDelayAction(action));
  state.avOffsetTask = task.catch(() => {});
  return task.finally(() => {
    state.avOffsetPending -= 1;
    state.avOffsetSaving = state.avOffsetPending > 0;
    renderAvSyncControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
  });
}

async function performAvDelayAction(action) {
  const previousOffsetMs = currentAvOffsetMs();
  const activeElement = document.activeElement;
  activeElement?.setAttribute?.("aria-busy", "true");
  state.avOffsetSaving = true;
  renderAvSyncControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
  try {
    const decision = await queueLocalPlayerSettingsWrite(
      "/api/player/av-delay-action",
      action,
      { timeoutMs: avDelayRequestTimeoutMs },
    );
    if (!decision) return;
    if (decision.state) {
      // Native responses use the same revision/program acceptance as SSE;
      // an older HTTP acknowledgement cannot overwrite a newer Remote edit.
      acceptHostStateSnapshot(decision.state);
    } else {
      state.data.player_settings = {
        ...state.data?.player_settings,
        av_offset_ms: Number(decision?.effective_delay_ms || 0),
        av_delay: decision,
      };
    }
    render();
    resyncMountedLocalPlayerIfOffsetChanged(previousOffsetMs);
  } catch (error) {
    setAppMessage(error.message, true);
    render();
  } finally {
    activeElement?.removeAttribute?.("aria-busy");
    renderAvSyncControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
  }
}

function updateCacheSliderFill(value, minValue, maxValue) {
  const min = Number(minValue);
  const max = Number(maxValue);
  const current = Number(value);
  const ratio = max <= min ? 1 : (current - min) / (max - min);
  elements.cacheLimitSlider.style.setProperty("--slider-progress", `${ratio * 100}%`);
}

async function handlePlaylistAction(button) {
  const itemId = button.dataset.id;
  const action = button.dataset.action;

  const actionMap = {
    remove: ["/api/playlist/remove", { item_id: itemId }],
    "move-next": ["/api/playlist/move-next", { item_id: itemId }],
    "play-now": ["/api/playlist/play-now", { item_id: itemId }],
    "retry-cache": [
      "/api/cache/retry",
      {
        item_id: itemId,
        expected_item_incarnation_id: button.dataset.itemIncarnationId,
      },
    ],
  };

  const target = actionMap[action];
  if (!target) {
    return;
  }
  if (action !== "retry-cache" && state.data?.queue_mutation_version >= 1) {
    target[1].expected_queue_version = state.renderedQueue?.version || state.data.queue_version;
  }
  if (
    action === "play-now"
    && manualTransitionOverlaySeconds(state.data) > 0
    && state.localAdvanceInFlight
  ) {
    return;
  }
  if (button.getAttribute("aria-busy") === "true") {
    return;
  }
  const originallyDisabled = button.disabled;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");

  const shouldResumeOnFailure = state.localShouldBePlaying;
  let transitionGeneration = 0;
  if (action === "play-now" && manualTransitionOverlaySeconds(state.data) > 0) {
    clearLocalAdvanceDelay();
    state.pendingSongTransitionOverlayData = null;
    state.pendingSongTransitionGeneration = 0;
    transitionGeneration = registerManualTransitionHold(itemId);
    state.localAdvanceInFlight = true;
  }
  try {
    const previousData = state.data;
    const outcome = action === "retry-cache"
      ? await apiPostExactStateCommand(target[0], target[1])
      : {
        snapshotAccepted: await apiPostStateSnapshot(target[0], target[1]),
        commandApplied: true,
      };
    if (!outcome.commandApplied) {
      if (outcome.snapshotAccepted) {
        render();
      }
      return;
    }
    if (!outcome.snapshotAccepted) {
      return;
    }
    if (action === "play-now") {
      maybeShowSongTransitionOverlay(previousData, state.data, {
        force: true,
        generation: transitionGeneration,
      });
    }
    if (action === "play-now" || action === "move-next") {
      closeOpenMenus({ restoreFocus: true });
    }
    render();
  } catch (error) {
    if (
      transitionGeneration
      && transitionGeneration === state.manualTransitionHoldGeneration
    ) {
      clearLocalAdvanceDelay({ resetInFlight: true });
      state.localShouldBePlaying = shouldResumeOnFailure;
      syncMountedLocalPlayer(true);
    }
    setAppMessage(error.message, true);
  } finally {
    button.disabled = originallyDisabled;
    button.removeAttribute("aria-busy");
    if (!shouldHoldCurrentItemForTransition(state.data?.current_item)) {
      state.localAdvanceInFlight = false;
    }
  }
}

elements.addForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  const point = anchorPointForEvent(event.submitter || event, elements.addForm);
  await handleAdd("tail", point);
});

elements.searchForm?.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (state.searchModeState.local.loading) {
    return;
  }
  const query = String(elements.searchQuery.value || "").trim();
  const modeState = state.searchModeState.local;
  modeState.draft = String(elements.searchQuery.value || "");
  if (!query) {
    hideSearchResults();
    modeState.items = [];
    modeState.error = t("search.keywordRequired");
    modeState.message = "";
    setSearchMessage("");
    setAppMessage(modeState.error, true);
    return;
  }

  const seq = modeState.seq + 1;
  modeState.seq = seq;
  modeState.loading = true;
  modeState.submitted = query;
  modeState.error = "";
  modeState.message = t("search.localSearching");
  elements.searchButton.disabled = true;
  elements.searchButton.setAttribute("aria-busy", "true");
  setSearchMessage(modeState.message);
  try {
    const page = await searchGatchaCache(query);
    const items = page.items;
    if (modeState.seq !== seq) {
      return;
    }
    modeState.pageData = page;
    modeState.items = items;
    modeState.message = items.length ? "" : t("search.localNotFound");
    if (items.length) {
      renderSearchResults(items);
    } else {
      hideSearchResults();
    }
    setSearchMessage(modeState.message);
  } catch (error) {
    if (modeState.seq === seq) {
      modeState.items = [];
      modeState.error = error.message;
      hideSearchResults();
      setSearchMessage("");
      setAppMessage(modeState.error, true);
    }
  } finally {
    if (modeState.seq === seq) {
      modeState.loading = false;
      elements.searchButton.disabled = false;
      elements.searchButton.removeAttribute("aria-busy");
      syncHostSearchCounts();
    }
  }
});

elements.searchQuery?.addEventListener("input", () => {
  state.searchModeState.local.draft = elements.searchQuery.value;
});

function searchResultRequestTarget(event, container) {
  if (event.target.closest("button[data-dev-action]")) {
    return null;
  }
  const button = event.target.closest("button[data-url]");
  if (button && container?.contains(button)) {
    return {
      url: String(button.dataset.url || "").trim(),
      anchor: button,
      button,
    };
  }
  return null;
}

function openSearchResultDetail(event, container, source) {
  if (!searchDetailController || !container || event.target.closest("button[data-url]")) {
    return false;
  }
  if (event.target.closest("button[data-dev-action]")) {
    return false;
  }
  const card = event.target.closest(".search-result-item[data-url]");
  if (!card || !container.contains(card)) {
    return false;
  }
  const item = searchResultItemByElement.get(card);
  if (!item) {
    return false;
  }
  const origin = requestDetailOriginForContainer(card, source);
  if (!origin?.key) {
    return false;
  }
  const selectedKey = requestResultItemKey(item);
  const selected = state.requestDetailSelections[origin.key];
  selected.selectedKey = selectedKey;
  selected.origin = { ...origin };
  selected.focusElement = card;
  selected.closedForNavigation = false;
  state.activeRequestDetailOriginKey = origin.key;
  Array.from(container.querySelectorAll?.(".search-result-item") || []).forEach((row) => {
    if (row.dataset.requestResultOrigin !== origin.key) {
      return;
    }
    const isSelected = row === card;
    row.classList.toggle("is-selected", isSelected);
    row.setAttribute("aria-current", isSelected ? "true" : "false");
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
    detailSource: source,
    detailOrigin: { ...origin },
    detailSelectedKey: selectedKey,
  });
  return true;
}

function initSearchDetailController() {
  if (searchDetailController || !window.BilikaraSongDetail) {
    return;
  }
  const container = elements.requestWorkspace;
  searchDetailController = window.BilikaraSongDetail.createSongDetailController({
    container,
    resolveContainer: () => ["android", "ios"].includes(document.documentElement.dataset.hostPlatform) ? document.body : container,
    t,
    requestButtonClass: "next-button",
    nextButtonClass: "toolbar-button",
    onOpenExternal: openBilibiliVideo,
    resolveReturnFocus: resolveRequestDetailReturnFocus,
    onClose: ({ item, reason }) => {
      const originKey = String(item?.detailOrigin?.key || state.activeRequestDetailOriginKey || "");
      const selected = originKey ? state.requestDetailSelections?.[originKey] : null;
      if (selected && reason !== "navigation") {
        selected.closedForNavigation = false;
      }
      if (state.activeRequestDetailOriginKey === originKey) {
        state.activeRequestDetailOriginKey = "";
      }
    },
    onRequest: (url, position, item) => handleAddByUrl(
      url,
      position,
      anchorPointForEvent({}, searchDetailController?.root || container),
      String(item?.detailSource || "modalSearch"),
      { originatedFromDetail: true },
    ),
  });
}

elements.searchResults.addEventListener("click", async (event) => {
  if (openSearchResultDetail(event, elements.searchResults, "search")) {
    return;
  }
  const target = searchResultRequestTarget(event, elements.searchResults);
  if (!target) {
    return;
  }
  if (!target.url || (target.button && target.button.disabled)) {
    return;
  }

  let originalText = "";
  if (target.button) {
    target.button.disabled = true;
    target.button.setAttribute("aria-busy", "true");
    originalText = target.button.textContent;
    target.button.textContent = t("search.adding") || "添加中...";
  }
  try {
    await handleAddByUrl(target.url, "tail", anchorPointForEvent(event, target.anchor), "search");
  } finally {
    if (target.button) {
      target.button.disabled = false;
      target.button.removeAttribute("aria-busy");
      target.button.textContent = originalText;
    }
  }
});

async function handleSharedSearchSubmit(event) {
  event.preventDefault();
  const modeState = state.searchModeState.shared;
  if (state.sharedSearchLoading || modeState.loading) {
    return;
  }
  const query = String(elements.sharedSearchQuery?.value || "").trim();
  modeState.draft = String(elements.sharedSearchQuery?.value || "");
  if (!query) {
    hideSharedSearchResults();
    modeState.items = [];
    modeState.error = t("search.keywordRequired");
    modeState.message = "";
    setSharedSearchMessage("");
    setAppMessage(modeState.error, true);
    return;
  }

  state.sharedSearchLoading = true;
  modeState.loading = true;
  modeState.submitted = query;
  modeState.error = "";
  if (elements.sharedSearchButton) {
    elements.sharedSearchButton.disabled = true;
    elements.sharedSearchButton.setAttribute("aria-busy", "true");
  }
  const searchSeq = state.sharedSearchSeq + 1;
  state.sharedSearchSeq = searchSeq;
  const seenBvids = new Set();
  const collectedItems = [];
  if (elements.sharedSearchResults) {
    elements.sharedSearchResults.innerHTML = "";
    elements.sharedSearchResults.classList.remove("hidden");
  }
  setSharedSearchMessage(t("search.sharedSearching"));
  try {
    const page = await searchCatalog(query);
    const poolItems = page.items;
    if (state.sharedSearchSeq !== searchSeq) {
      return;
    }
    const freshItems = poolItems.filter((item) => {
      const bvid = String(item?.bvid || "").trim();
      if (!bvid || seenBvids.has(bvid)) {
        return false;
      }
      seenBvids.add(bvid);
      return true;
    });
    if (freshItems.length) {
      collectedItems.push(...freshItems);
      if (!androidBrowseEnabled()) appendSearchResultItems(elements.sharedSearchResults, freshItems);
    }
    if (state.sharedSearchSeq !== searchSeq) {
      return;
    }
    if (!collectedItems.length) {
      hideSharedSearchResults();
    }
    modeState.pageData = page;
    modeState.items = collectedItems;
    if (androidBrowseEnabled() && collectedItems.length) renderSearchResultItems(elements.sharedSearchResults, collectedItems);
    modeState.message = collectedItems.length ? "" : t("search.sharedNoResults");
    setSharedSearchMessage(modeState.message);
  } catch (error) {
    if (state.sharedSearchSeq === searchSeq) {
      modeState.items = [];
      modeState.error = error.message;
      hideSharedSearchResults();
      setSharedSearchMessage("");
      setAppMessage(modeState.error, true);
    }
  } finally {
    if (state.sharedSearchSeq === searchSeq) {
      state.sharedSearchLoading = false;
      modeState.loading = false;
      if (elements.sharedSearchButton) {
        elements.sharedSearchButton.disabled = false;
        elements.sharedSearchButton.removeAttribute("aria-busy");
      }
      syncHostSearchCounts();
    }
  }
}

async function loadMoreHostSearchResults() {
  if (androidBrowseEnabled()) return;
  for (const [source, container] of [["local", elements.searchResults], ["shared", elements.sharedSearchResults]]) {
    const mode = state.searchModeState[source];
    const data = mode.pageData;
    if (!container?.getClientRects().length || container.closest("[hidden], .hidden")
      || mode.loading || mode.pageLoading || !data?.has_more) continue;
    const bottom = container.lastElementChild?.getBoundingClientRect().bottom;
    if (!Number.isFinite(bottom) || bottom > Math.min(container.getBoundingClientRect().bottom, window.innerHeight) + 200) continue;
    const query = mode.submitted;
    const sequence = source === "shared" ? state.sharedSearchSeq : mode.seq;
    mode.pageLoading = true;
    try {
      const page = await (source === "shared" ? searchCatalog : searchGatchaCache)(query,
        {offset:data.next_offset, limit:80});
      if (sequence !== (source === "shared" ? state.sharedSearchSeq : mode.seq)) continue;
      if (page.has_more && (!Number.isSafeInteger(page.next_offset) || page.next_offset <= data.next_offset)) {
        throw new Error(t("pagination.invalidResponse"));
      }
      mode.pageData = page;
      const seen = new Set(mode.items.map(item => item.bvid));
      const fresh = page.items.filter(item => !seen.has(item.bvid));
      mode.items.push(...fresh);
      appendSearchResultItems(container, fresh);
    } catch (error) {
      if (sequence === (source === "shared" ? state.sharedSearchSeq : mode.seq)) setAppMessage(error.message, true);
    } finally { mode.pageLoading = false; syncHostSearchCounts(); }
  }
}
elements.requestWorkspace?.addEventListener("scroll", loadMoreHostSearchResults, true);
window.addEventListener("scroll", loadMoreHostSearchResults, {passive:true});

elements.sharedSearchForm?.addEventListener("submit", handleSharedSearchSubmit);
elements.sharedSearchQuery?.addEventListener("input", () => {
  state.searchModeState.shared.draft = elements.sharedSearchQuery.value;
});

elements.sharedSearchResults?.addEventListener("click", async (event) => {
  if (openSearchResultDetail(event, elements.sharedSearchResults, "shared")) {
    return;
  }
  const target = searchResultRequestTarget(event, elements.sharedSearchResults);
  if (!target) {
    return;
  }
  if (!target.url || (target.button && target.button.disabled)) {
    return;
  }
  let originalText = "";
  if (target.button) {
    target.button.disabled = true;
    target.button.setAttribute("aria-busy", "true");
    originalText = target.button.textContent;
    target.button.textContent = t("search.adding") || "添加中...";
  }
  try {
    await handleAddByUrl(target.url, "tail", anchorPointForEvent(event, target.anchor), "shared");
  } finally {
    if (target.button) {
      target.button.disabled = false;
      target.button.removeAttribute("aria-busy");
      target.button.textContent = originalText;
    }
  }
});

elements.sessionUserForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  await addSessionUser();
});


elements.queueNextButton.addEventListener("click", async (event) => {
  const point = anchorPointForEvent(event, elements.queueNextButton);
  await handleAdd("next", point);
});

elements.resortPlaylistButton?.addEventListener("click", async () => {
  if (elements.resortPlaylistButton.disabled) {
    return;
  }

  const prevText = elements.resortPlaylistButton.textContent;
  elements.resortPlaylistButton.disabled = true;
  elements.resortPlaylistButton.setAttribute("aria-busy", "true");
  elements.resortPlaylistButton.textContent = t("gatcha.adding") || "处理中…";

  try {
    await resortPlaylistByCycle();
  } catch (error) {
    setAppMessage(error.message, true);
  } finally {
    elements.resortPlaylistButton.disabled = false;
    elements.resortPlaylistButton.removeAttribute("aria-busy");
    elements.resortPlaylistButton.textContent = prevText;
  }
});

elements.copyRemoteUrlButton.addEventListener("click", async () => {
  await copyRemoteAction(elements.copyRemoteUrlButton, elements.remoteUrlLink);
});

async function copyRemoteAction(button, link) {
  if (!button || button.disabled || button.getAttribute("aria-busy") === "true") return;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  try {
    await copyRemoteUrlFromLink(link);
  } finally {
    button.disabled = !link?.getAttribute("href") || link.getAttribute("aria-disabled") === "true";
    button.removeAttribute("aria-busy");
  }
}

async function refreshHostNetwork(event) {
  const button = event.currentTarget;
  await runRequestBusyAction(button, t("network.refreshing"), async () => {
    button.dataset.i18n = "network.refreshing";
    button.textContent = t(button.dataset.i18n);
    try {
      await apiPost("/api/network/refresh");
    } catch (error) {
      if (error.status === 404 || error.code === "unsupported") {
        state.networkRefreshUnsupported = true;
        document.getElementById("host-network-tools").hidden = true;
      } else {
        const key = {network_refresh_busy: "network.refreshBusy", network_unavailable: "network.monitorUnavailable"}[error.code];
        setAppMessage(t(key || "network.refreshFailed"), true);
      }
    } finally {
      button.dataset.i18n = "network.refresh";
      button.textContent = t(button.dataset.i18n);
    }
  });
}

document.getElementById("host-network-refresh")?.addEventListener("click", refreshHostNetwork);
elements.remotePopoverCopyLink?.addEventListener("click", () => {
  void copyRemoteAction(elements.remotePopoverCopyLink, elements.remotePopoverUrlLink);
});

elements.internetRemoteCopyLink?.addEventListener("click", () => {
  void copyRemoteAction(elements.internetRemoteCopyLink, elements.internetRemoteUrlLink);
});

document.addEventListener("bilikara:internet-remote-feedback", (event) => {
  const detail = event.detail && typeof event.detail === "object" ? event.detail : {};
  const message = String(detail.message || "").trim();
  if (message) setAppMessage(message, Boolean(detail.error));
});

elements.backupActionButton.addEventListener("click", async () => {
  if (elements.backupActionButton.disabled) {
    return;
  }
  const previousText = elements.backupActionButton.textContent;
  elements.backupActionButton.disabled = true;
  elements.backupActionButton.setAttribute("aria-busy", "true");
  elements.backupActionButton.textContent = t("gatcha.adding");
  try {
    if (state.backupBannerMode === "previous_session") {
      await continuePreviousSession();
    } else {
      await discardBackup();
    }
  } finally {
    elements.backupActionButton.disabled = false;
    elements.backupActionButton.removeAttribute("aria-busy");
    elements.backupActionButton.textContent = previousText;
  }
});

elements.dismissBackupButton.addEventListener("click", () => {
  dismissBackupBanner();
});

elements.backupBanner.addEventListener("pointerenter", (event) => {
  if (!cacheAdvancedInfoSupportsHover(event)) return;
  pauseBackupBannerTimer();
});

elements.backupBanner.addEventListener("pointerleave", (event) => {
  if (!cacheAdvancedInfoSupportsHover(event)) return;
  resumeBackupBannerTimer();
});

elements.dismissBackupButton.addEventListener("pointerenter", (event) => {
  if (!cacheAdvancedInfoSupportsHover(event)) return;
  state.backupDismissHover = true;
  updateBackupDismissButton();
});

elements.dismissBackupButton.addEventListener("pointerleave", (event) => {
  if (!cacheAdvancedInfoSupportsHover(event)) return;
  state.backupDismissHover = false;
  updateBackupDismissButton();
});

elements.dismissBackupButton.addEventListener("focus", () => {
  state.backupDismissHover = true;
  updateBackupDismissButton();
});

elements.dismissBackupButton.addEventListener("blur", () => {
  state.backupDismissHover = false;
  updateBackupDismissButton();
});

let contributorSettingsOpen = false;
let contributorRequest = 0;
let contributorSaving = false;

function contributorStatus(label) {
  const status = document.getElementById("pool-contributor-status");
  status.dataset.i18n = label;
  status.textContent = t(label);
}

async function syncContributorSettings(workspaceVisible) {
  const group = document.getElementById("pool-contributor-settings");
  if (!group) return;
  group.hidden = !state.data?.capabilities?.native_host;
  const open = !group.hidden && workspaceVisible;
  if (contributorSettingsOpen === open) return;
  contributorSettingsOpen = open;
  if (!open) {
    document.getElementById("pool-contributor-key").value = "";
    return;
  }
  if (contributorSaving) return;
  const sequence = ++contributorRequest;
  const url = "/api/catalog/contributor-key";
  try {
    const response = await fetchHostApi(url, {headers: clientHeaders()});
    const result = await parseApiResponse(response, url);
    if (!response.ok || !result.ok) throw Error();
    if (sequence === contributorRequest) contributorStatus(result.data.configured ? "poolContributor.set" : "poolContributor.unset");
  } catch {
    if (sequence === contributorRequest) contributorStatus("poolContributor.failed");
  }
}

async function saveContributorKey(clear) {
  if (contributorSaving) return;
  const input = document.getElementById("pool-contributor-key");
  const key = clear ? "" : input.value.trim();
  if (!clear && !key) { input.focus(); return; }
  contributorSaving = true;
  ++contributorRequest;
  const save = document.getElementById("pool-contributor-save");
  const remove = document.getElementById("pool-contributor-clear");
  const button = clear ? remove : save;
  input.disabled = save.disabled = remove.disabled = true;
  button.setAttribute("aria-busy", "true");
  button.textContent = t("remoteIdentity.saving");
  try {
    const result = await apiPost("/api/catalog/contributor-key", {key});
    input.value = "";
    contributorStatus(result.configured ? "poolContributor.set" : "poolContributor.unset");
  } catch {
    contributorStatus("poolContributor.failed");
  } finally {
    contributorSaving = false;
    input.disabled = save.disabled = remove.disabled = false;
    button.removeAttribute("aria-busy");
    button.textContent = t(button.dataset.i18n);
  }
}

function bindContributorSettings() {
  document.getElementById("pool-contributor-form")?.addEventListener("submit", event => {
    event.preventDefault();
    void saveContributorKey(false);
  });
  document.getElementById("pool-contributor-clear")?.addEventListener("click", () => void saveContributorKey(true));
}

elements.cacheSettingsToggle.addEventListener("click", () => {
  state.cacheSettingsOpen = !state.cacheSettingsOpen;
  if (state.cacheSettingsOpen) {
    setRemoteQrPinned(false, { dismissTransient: true });
    state.presentationSettingsOpen = false;
    syncPresentationPanelVisibility();
  }
  syncCachePanelVisibility({ reopen: state.cacheSettingsOpen });
});

function bindHostContextualInfo(region, { actionHelp = true } = {}) {
  const info = region.matches(".cache-advanced-info") ? region : region.querySelector(".cache-advanced-info");
  // A settings heading also hosts actions and status; only its info control
  // shows help on hover there, as in the phone-access menu.
  const hoverTarget = (region.closest("#remote-mini-popover") || region.matches(".settings-section-heading")) ? info : region;
  if (actionHelp) region.addEventListener("click", (event) => {
    const button = event.target.closest(".cache-advanced-info-button");
    if (!button) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (info?.classList.contains("is-pinned")) {
      closeCacheAdvancedInfo();
      return;
    }
    closeCacheAdvancedInfo();
    setCacheAdvancedInfoVisible(info, { pinned: true });
  });
  hoverTarget?.addEventListener("pointerenter", (event) => {
    if (!info || !cacheAdvancedInfoSupportsHover(event) || info.classList.contains("is-visible")) {
      return;
    }
    if (cacheAdvancedInfoLeaveTimer) {
      window.clearTimeout(cacheAdvancedInfoLeaveTimer);
      cacheAdvancedInfoLeaveTimer = null;
    }
    if (cacheAdvancedInfoHoverTimer) {
      window.clearTimeout(cacheAdvancedInfoHoverTimer);
    }
    cacheAdvancedInfoHoverTimer = window.setTimeout(() => {
      cacheAdvancedInfoHoverTimer = null;
      if (hoverTarget.matches(":hover")) {
        showCacheAdvancedInfoTransient(info, "pointer");
      }
    }, cacheAdvancedInfoHoverDelayMs);
  });
  hoverTarget?.addEventListener("pointerleave", () => {
    if (cacheAdvancedInfoHoverTimer) {
      window.clearTimeout(cacheAdvancedInfoHoverTimer);
      cacheAdvancedInfoHoverTimer = null;
    }
    if (cacheAdvancedInfoLeaveTimer) {
      window.clearTimeout(cacheAdvancedInfoLeaveTimer);
    }
    cacheAdvancedInfoLeaveTimer = window.setTimeout(() => {
      cacheAdvancedInfoLeaveTimer = null;
      if (
        !info?.classList.contains("is-pinned")
        && !hoverTarget.matches(":hover")
        && !info?.contains(document.activeElement)
      ) {
        info?.classList.remove("is-visible");
        info?.querySelector(".cache-advanced-info-button")?.setAttribute("aria-expanded", "false");
        resetContextualTooltipPosition(info);
      }
    }, cacheAdvancedInfoLeaveDelayMs);
  });
  region.addEventListener("focusin", (event) => {
    if (actionHelp && !event.target.closest(".cache-advanced-info-button")) {
      return;
    }
    showCacheAdvancedInfoTransient(info, "keyboard");
  });
  region.addEventListener("focusout", () => {
    window.setTimeout(() => {
      if (
        !info?.classList.contains("is-pinned")
        && !region.contains(document.activeElement)
        && !region.matches(":hover")
      ) {
        info?.classList.remove("is-visible");
        info?.querySelector(".cache-advanced-info-button")?.setAttribute("aria-expanded", "false");
        resetContextualTooltipPosition(info);
      }
    }, 0);
  });
}
document.querySelectorAll(".cache-contextual-info-region").forEach(region => bindHostContextualInfo(region));

elements.hostWorkspaceButtons?.forEach((button) => {
  button.addEventListener("click", () => {
    activateHostWorkspace(button.dataset.hostWorkspace, { inputOrigin: "pointer" });
  });
  button.addEventListener("keydown", handleHostWorkspaceRailKeydown);
});

elements.stageControlsToggle?.addEventListener("click", (event) => {
  event.preventDefault();
  if (stageControlsAreInline()) {
    return;
  }
  setStageControlTrayOpen(!state.stageControlTrayOpen);
});

elements.stageControlsClose?.addEventListener("click", () => {
  if (stageControlsAreInline()) {
    return;
  }
  setStageControlTrayOpen(false, { restoreFocus: true });
});

elements.stageControlBackdrop?.addEventListener("click", () => {
  setStageControlTrayOpen(false, { restoreFocus: true });
});

elements.stageControlTray?.addEventListener("keydown", (event) => {
  if (event.key !== "Tab" || !state.stageControlTrayOpen || stageControlsAreInline()) {
    return;
  }
  const focusable = [...elements.stageControlTray.querySelectorAll(
    'button:not(:disabled):not([hidden]), input:not(:disabled):not([hidden]), select:not(:disabled):not([hidden]), [tabindex]:not([tabindex="-1"]):not([hidden])',
  )].filter((element) => !element.closest("[hidden], [inert]"));
  if (!focusable.length) {
    return;
  }
  const first = focusable[0];
  const last = focusable[focusable.length - 1];
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault();
    last.focus({ preventScroll: true });
  } else if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault();
    first.focus({ preventScroll: true });
  }
});

for (const eventName of ["wheel", "touchmove"]) {
  elements.hostWorkspaceBackdrop?.addEventListener(
    eventName,
    (event) => event.preventDefault(),
    { passive: false },
  );
}

elements.remoteMiniTrigger?.addEventListener("focus", () => {
  elements.remoteMiniControl?.classList.remove("is-qr-dismissed");
  syncRemoteQrPreviewLayer();
  scheduleTopControlPopoverPositionSync();
});

elements.remoteMiniControl?.addEventListener("pointerenter", (event) => {
  if (!cacheAdvancedInfoSupportsHover(event)) return;
  elements.remoteMiniControl?.classList.remove("is-qr-dismissed");
  syncRemoteQrPreviewLayer();
  scheduleTopControlPopoverPositionSync();
});

elements.remoteMiniControl?.addEventListener("pointerleave", () => {
  syncRemoteQrPreviewLayer();
});
elements.remoteMiniControl?.addEventListener("focusout", () => {
  queueMicrotask(syncRemoteQrPreviewLayer);
});

elements.remoteMiniTrigger?.addEventListener("click", () => {
  const wasPinned = state.remoteQrPinned;
  setRemoteQrPinned(!wasPinned, { dismissTransient: wasPinned });
});

elements.presentationSettingsToggle?.addEventListener("click", async () => {
  state.presentationSettingsOpen = !state.presentationSettingsOpen;
  if (state.presentationSettingsOpen) {
    setRemoteQrPinned(false, { dismissTransient: true });
    state.cacheSettingsOpen = false;
    syncCachePanelVisibility();
  }
  syncPresentationPanelVisibility();
  if (state.presentationSettingsOpen) {
    await refreshPresentationDisplays();
  }
});

elements.presentationDisplayList?.addEventListener("click", (event) => {
  const option = event.target.closest("[data-presentation-display-id]");
  if (!option || option.disabled) {
    return;
  }
  selectPresentationDisplay(option.dataset.presentationDisplayId || "");
});

elements.presentationHostDisplayList?.addEventListener("click", (event) => {
  const option = event.target.closest("[data-presentation-host-display-id]");
  if (!option || option.disabled) {
    return;
  }
  selectPresentationHostDisplay(option.dataset.presentationHostDisplayId || "");
});

function hostRestartContext(requirePresentation = true) {
  const item = state.data?.current_item, generation = state.data?.playback_generation;
  const network = networkOutputOwnsPlayback();
  return { key: `${item?.id}:${item?.item_incarnation_id}:${generation}`,
    itemId: item?.id, generation, title: item?.display_title || item?.title,
    enabled: Boolean(item && (!requirePresentation || network || presentationCompositionActive() || usesIosApplicationTransport()) && !state.presentationHostControlBusy
      && (network ? !state.data.media_output.busy && !globalThis.BilikaraMediaOutput?.busy?.()
        : state.hostPlaybackSession?.readyCommitted && isCurrentHostPlaybackSession(state.hostPlaybackSession))) };
}
function setHostRestartBusy(busy) {
  state.presentationHostControlBusy = busy;
  renderPresentationHostSurface();
}
async function restartHostPlayback(context) {
  await globalThis.BilikaraPlaybackRestart.restart({ context,
    isCurrent: () => hostRestartContext(false).key === context.key,
    post: async (url, payload) => {
      const outcome = await apiPostExactStateCommand(url, payload);
      // Host-originated responses can precede their identical SSE snapshot.
      // Consume accepted controls now; duplicate snapshots retain the FIFO guard.
      if (outcome.snapshotAccepted) render();
      return outcome;
    } });
  setFormMessage(t("player.restartSent"));
}
playbackRestartMenu = globalThis.BilikaraPlaybackRestart?.create({
  extraHintControls: [{button: elements.playerFullscreenButton,
    enabled: () => ["android", "ios"].includes(document.documentElement.dataset.hostPlatform) && !isPlayerPanelFullscreen()}],
  hoverHints: true,
  alwaysInline: true,
  firstUse: globalThis.BilikaraPlaybackRestart.firstUseStore?.("host", tauriInvoke("presentation")) || null,
  anchor: elements.presentationHostNext, iconSource: elements.presentationHostBack,
  getContext: hostRestartContext, label: t,
  onBusy: setHostRestartBusy, onRestart: restartHostPlayback,
  onError: () => setFormMessage(t("player.restartFailed"), true),
});

document.querySelectorAll("[data-presentation-host-action]").forEach((button) => {
  button.addEventListener("click", () => {
    handlePresentationHostControl(button.dataset.presentationHostAction || "", button)
      .catch((error) => setAppMessage(error?.message || String(error), true));
  });
});

elements.presentationHostProgress?.addEventListener("input", () => {
  state.presentationHostProgressScrubbing = true;
  paintPresentationHostProgress(
    Number(elements.presentationHostProgress?.value || 0),
    Number(elements.presentationHostProgress?.max || 0),
  );
});

elements.presentationHostProgress?.addEventListener("change", () => {
  handlePresentationHostControl("seek", elements.presentationHostProgress)
    .catch((error) => setAppMessage(error?.message || String(error), true));
});

elements.presentationRefreshButton?.addEventListener("click", () => {
  refreshPresentationDisplays({ announceError: true }).catch(() => {});
});

elements.presentationIdentifyButton?.addEventListener("click", () => {
  showPresentationDisplayIdentifiers({ announceError: true }).catch(() => {});
});

elements.bbdownLoginButton?.addEventListener("click", async () => {
  if (elements.bbdownLoginButton.disabled) return;
  const loggedIn = Boolean(state.data?.bbdown?.login?.logged_in || state.data?.bbdown?.logged_in);
  if (!loggedIn) {
    await startBBDownLogin({ force: true });
    return;
  }
  if (["android", "ios"].includes(document.documentElement.dataset.hostPlatform)
      && elements.bbdownLoginButton.dataset.logoutArmed !== "true") {
    elements.bbdownLoginButton.dataset.logoutArmed = "true";
    syncAndroidLoginLabel();
    return;
  }
  const button = elements.bbdownLoginButton;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  try {
    await apiPostStateSnapshot("/api/bbdown/logout");
    setAppMessage(t("service.bbdownLoggedOut"));
    render();
  } catch (error) {
    setAppMessage(error.message, true);
  } finally {
    button.disabled = false;
    button.removeAttribute("aria-busy");
    syncAndroidLoginLabel();
  }
});

elements.bbdownLoginLink?.addEventListener("click", async event => {
  event.preventDefault();
  const link = elements.bbdownLoginLink;
  if (link.hidden || !link.hasAttribute("href") || link.getAttribute("aria-busy") === "true") return;
  const url = link.href;
  link.setAttribute("aria-busy", "true");
  const desktop = document.documentElement.dataset.hostPlatform === "desktop";
  const controls = desktop ? [elements.bbdownLoginButton, elements.bbdownLoginRefresh]
    .filter(Boolean).map(button => ({button, disabled: button.disabled})) : [];
  if (desktop) state.bbdownWebLoginRequesting = true;
  for (const {button} of controls) { button.disabled = true; button.setAttribute("aria-busy", "true"); }
  try {
    if (document.documentElement.dataset.hostPlatform === "android") {
      if (!window.BilikaraAndroidPlatform?.openLoginLink) throw new Error(t("service.loginLinkUnavailable"));
      await window.BilikaraAndroidPlatform.openLoginLink(url);
    } else if (document.documentElement.dataset.hostPlatform === "ios") {
      if (!window.BilikaraIosPlatform?.openLoginLink) throw new Error(t("service.loginLinkUnavailable"));
      await window.BilikaraIosPlatform.openLoginLink(url);
    } else if (desktop) {
      await window.BilikaraDesktopPlatform.openBilibiliLogin();
    } else window.open(url, "_blank", "noopener,noreferrer");
  } catch (error) { setAppMessage(desktop && typeof error === "string" ? error : t("service.loginLinkUnavailable"), true); }
  finally {
    if (desktop) state.bbdownWebLoginRequesting = false;
    for (const {button, disabled} of controls) { button.disabled = disabled; button.removeAttribute("aria-busy"); }
    link.removeAttribute("aria-busy");
    if (desktop) {
      try { await fetchState(); }
      catch (error) { setAppMessage(error.message || t("error.stateFailed"), true); }
    }
  }
});

window.addEventListener("bilikara:ios-login-return", event => {
  if (document.documentElement.dataset.nativeHost !== "true"
      || document.documentElement.dataset.hostPlatform !== "ios" || state.desktopClosing) return;
  // The existing Rust login worker/poller owns completion and credentials.
  // Returning from Safari only refreshes its latest authoritative snapshot.
  // The same visibility event also renews WebKit's foreground read lease.
  // Let that owner refresh once; focus/reply/BFCache returns still refresh here.
  if (event.detail?.source === "visibilitychange" && state.hasValidStateResponse && isWebKitPlaybackRuntime()) return;
  void pollHostState({replace:true});
});

window.addEventListener("bilikara:ios-fullscreen-reset", () => {
  if (document.documentElement.dataset.nativeHost !== "true"
      || document.documentElement.dataset.hostPlatform !== "ios") return;
  state.playerFullscreenRevision += 1;
  elements.playerPanel?.classList.remove("is-tauri-fullscreen", "is-native-transport-revealed");
  document.body?.classList.remove("is-tauri-fullscreen-active");
  handleFullscreenChange();
});

elements.bbdownLoginRefresh?.addEventListener("click", async () => {
  await startBBDownLogin({ force: true });
});

elements.cacheLimitSlider.addEventListener("input", (event) => {
  const currentValue = Number(event.target.value || "1");
  state.cacheLimitDraftValue = currentValue;
  const minValue = Number(elements.cacheLimitSlider.min || "1");
  const maxValue = Number(elements.cacheLimitSlider.max || "5");
  updateCacheSliderFill(currentValue, minValue, maxValue);
  elements.cacheLimitScale.querySelectorAll("span").forEach((mark) => {
    mark.classList.toggle("active", Number(mark.textContent || "0") === currentValue);
  });
});

elements.cacheLimitSlider.addEventListener("change", async (event) => {
  await setCacheLimit(Number(event.target.value || "1"));
});

elements.advanceDelaySlider?.addEventListener("input", (event) => {
  const currentValue = Number(event.target.value || "1");
  state.advanceDelayDraftValue = currentValue;
  updateAdvanceDelaySliderFill(currentValue);
  elements.advanceDelayScale.querySelectorAll("span").forEach((mark) => {
    mark.classList.toggle("active", Number(mark.textContent || "0") === currentValue);
  });
});

elements.advanceDelaySlider?.addEventListener("change", async (event) => {
  await setAdvanceDelay(Number(event.target.value || "1"));
});

elements.cacheQualitySelect?.addEventListener("change", async (event) => {
  const quality = String(event.target.value || "").trim();
  if (!quality || quality === String(state.data?.cache_policy?.video_quality || "")) {
    return;
  }
  const selectedLabel = event.target.selectedOptions?.[0]?.textContent || quality;
  await setCachePolicyPreference(
    { video_quality: quality },
    t("service.qualityUpdated", { quality: selectedLabel }),
  );
});

elements.cacheDownloadSourceSelect?.addEventListener("change", async (event) => {
  const downloadSource = String(event.target.value || "").trim();
  if (!downloadSource || downloadSource === String(state.data?.cache_policy?.download_source || "")) {
    return;
  }
  const selectedLabel = event.target.selectedOptions?.[0]?.textContent || downloadSource;
  await setDownloadSourcePreference(downloadSource, selectedLabel);
});

elements.cacheHiresCheckbox?.addEventListener("change", async (event) => {
  const audioHires = Boolean(event.target.checked);
  if (audioHires === Boolean(state.data?.cache_policy?.audio_hires)) {
    return;
  }
  await setCachePolicyPreference(
    { audio_hires: audioHires },
    audioHires ? t("service.hiresEnabled") : t("service.hiresDisabled"),
  );
});

elements.resetOffsetCheckbox?.addEventListener("change", async (event) => {
  const resetOffset = Boolean(event.target.checked);
  if (resetOffset === Boolean(state.data?.cache_policy?.reset_offset_on_next)) {
    return;
  }
  await setCachePolicyPreference(
    { reset_offset_on_next: resetOffset },
    resetOffset ? t("service.resetOffsetEnabled") : t("service.resetOffsetDisabled"),
  );
});

elements.updatePreviewCheckbox?.addEventListener("change", async (event) => {
  const hadVisibleUpdate = shouldPresentCurrentChannelUpdate();
  if (!await saveUpdatePreference(event.target, "preview")) return;
  state.manualUpdateCheck = null;
  state.updateManualVisibleChannel = "";
  renderUpdatePreviewControl();
  if (hadVisibleUpdate) {
    await requestAppUpdateCheck({
      automatic: state.updateAutomaticEnabled,
      force: true,
    });
  }
});

elements.updateAutomaticCheckbox?.addEventListener("change", async (event) => {
  if (!await saveUpdatePreference(event.target, "automatic")) return;
  state.manualUpdateCheck = null;
  state.updateManualVisibleChannel = "";
  renderUpdatePreviewControl();
  if (state.updateAutomaticEnabled) {
    await requestAppUpdateCheck({ automatic: true, force: true });
  }
});

const performanceRecordButton = document.getElementById("performance-record-button");
const performanceRow = document.getElementById("performance-diagnostics-row");
if (performanceRow && typeof tauriInvoke() === "function") performanceRow.hidden = false;
performanceRecordButton?.addEventListener("click", () => {
  state.diagnosticsCopyController = null;
  if (state.performanceRecording) {
    state.lastPerformanceRecording = state.performanceRecording.stop();
    state.performanceRecording = null;
  } else {
    const invoke = tauriInvoke();
    state.performanceRecording = window.BilikaraPerformanceRecording.start({
      frame:elements.playerFrame,
      nativeSnapshot:invoke ? inventory => invoke("performance_environment", {inventory}) : null,
      getFrozen:() => state.stageLayoutFrozen,
      getMediaOutput:() => state.data?.media_output,
      getDualScreen:() => state.presentationSession?.mode === "localDualScreen"
        && ["active", "activating"].includes(state.presentationSession.phase),
      getLayout:() => ({
        columns:document.documentElement.dataset.hostColumns || null,
        controls:elements.appShell.dataset.stageControlsLayout || null,
        width:parseFloat(elements.playerPanel.style.getPropertyValue("--stage-frame-inline-size")) || 0,
        height:parseFloat(elements.playerPanel.style.getPropertyValue("--stage-frame-block-size")) || 0,
      }),
    });
    state.lastPerformanceRecording = null;
  }
  const key = state.performanceRecording ? "service.stopPerformance" : "service.startPerformance";
  performanceRecordButton.dataset.i18n = key;
  performanceRecordButton.setAttribute("aria-pressed", String(Boolean(state.performanceRecording)));
  performanceRecordButton.textContent = t(key);
});
document.getElementById("performance-freeze")?.addEventListener("change", event => {
  state.stageLayoutFrozen = event.currentTarget.checked;
  state.diagnosticsCopyController = null;
  state.performanceRecording?.controlsChanged();
  if (!state.stageLayoutFrozen) schedulePersistentStageMeasurement();
});
void setupDiagnosticsButtons();
window.addEventListener("bilikara:webview-diagnostics-error", event => setAppMessage(event.detail, true));

elements.avSyncPanel?.addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-step], button[data-reset-av-offset], button[data-av-delay-lock]");
  if (!button) {
    return;
  }
  if (button.disabled) {
    return;
  }
  if (button.hasAttribute("data-reset-av-offset")) {
    await dispatchAvDelayAction({ type: "reset_local" });
    return;
  }
  if (button.hasAttribute("data-av-delay-lock")) {
    await dispatchAvDelayAction({ type: "toggle_lock" });
    return;
  }
  const step = Number(button.dataset.step || 0);
  if (!Number.isFinite(step) || step === 0) {
    return;
  }
  await dispatchAvDelayAction({ type: "adjust", delta_ms: step });
});

elements.avOffsetInput?.addEventListener("change", async (event) => {
  await setAvOffset(event.target.value);
});

elements.avOffsetInput?.addEventListener("keydown", async (event) => {
  if (event.key !== "Enter") {
    return;
  }
  event.preventDefault();
  await setAvOffset(event.target.value);
});

globalThis.BilikaraVolumeControl?.bind({
  slider: elements.volumeSlider,
  value: elements.volumeValue,
  mute: elements.volumeMuteButton,
  t,
  getValue: currentHostVolumePercent,
  getAutomatic: () => state.data?.automatic_volume,
  bindInfo: (region) => bindHostContextualInfo(region),
  closeInfo: () => closeCacheAdvancedInfo(),
  onAutomatic: async (payload) => {
    const next = await apiPost('/api/player/automatic-volume', payload);
    acceptHostStateSnapshot(next);
    syncLocalPlayerSettingsFromSnapshot(state.data?.player_settings);
    render();
  },
  onInput: (percent) => setLocalPlayerVolume(percent / 100),
  onCommit: (percent) => setLocalPlayerVolumeAndMuted(percent / 100, percent > 0 ? false : currentHostMuted()),
});

elements.volumeMuteButton?.addEventListener("click", () => {
  toggleLocalPlayerMute();
});

elements.keyShiftDecButton?.addEventListener("click", (event) => {
  const currentKey = Number(state.data?.player_settings?.key_shift ?? 0);
  applyKeyShiftControl(event.currentTarget, currentKey - 1);
});

elements.keyShiftIncButton?.addEventListener("click", (event) => {
  const currentKey = Number(state.data?.player_settings?.key_shift ?? 0);
  applyKeyShiftControl(event.currentTarget, currentKey + 1);
});

elements.keyShiftResetButton?.addEventListener("click", (event) => {
  applyKeyShiftControl(event.currentTarget, 0);
});

elements.keyShiftInput?.addEventListener("change", async (event) => {
  await applyKeyShiftControl(event.currentTarget, event.target.value);
});

elements.keyShiftInput?.addEventListener("keydown", async (event) => {
  if (event.key !== "Enter") {
    return;
  }
  event.preventDefault();
  await applyKeyShiftControl(event.currentTarget, event.target.value);
});

document.addEventListener("click", () => {
  resumeAudioContextBestEffort();
});

elements.clearPlaylistButton.addEventListener("click", (event) => {
  const point = anchorPointForEvent(event, elements.clearPlaylistButton);
  openConfirm({
    type: "clear-playlist",
    queueVersion: state.data?.queue_mutation_version >= 1 ? state.data.queue_version : undefined,
    message: t("list.clearConfirm"),
    x: point.x,
    y: point.y,
  });
});

elements.clearHistoryButton?.addEventListener("click", (event) => {
  const point = anchorPointForEvent(event, elements.clearHistoryButton);
  openConfirm({
    type: "clear-history",
    message: t("history.clearConfirm"),
    x: point.x,
    y: point.y,
  });
});

window.BilikaraPlayStats?.install({ t, workspace: document.getElementById("host-workspace-history"),
  request: (url, signal) => fetchHostApi(url, { headers: clientHeaders(), signal }) });

elements.historyExportButton?.addEventListener("click", (event) => {
  const point = anchorPointForEvent(event, elements.historyExportButton);
  loadPlayedSessions().catch((err) => {
    console.warn("加载历史场次失败:", err);
  });
  openConfirm({
    type: "export-history",
    source: "played",
    pageSize: 200,
    sourceSelect: true,
    pageSizeSelect: true,
    hideMessage: true,
    primaryLabel: t("history.exportImage"),
    secondaryLabel: t("history.exportCsv"),
    x: point.x,
    y: point.y,
  });
});

const fullscreenControlHover = window.BilikaraFullscreenControls.bind(elements.playerFullscreenControl, {
  enabled: () => isPlayerPanelFullscreen() && !state.playerFullscreenTransitioning,
  onEnter: syncPlayerFullscreenExpandedWidth,
});

state.playerFullscreenInteraction = window.BilikaraFullscreenControls.bindPlayer(elements.playerPanel, {
  active: () => isPlayerPanelFullscreen() && !presentationCompositionActive(),
  transitioning: () => state.playerFullscreenTransitioning,
  revealControls: revealMountedPlayerControlsForUserInteraction,
});

// Like the WebView video controls, a native stage's fullscreen transport is
// absent on entry, appears after deliberate input and hides with the idle
// cursor (CSS); keyboard focus inside it keeps it visible.
["pointermove", "pointerdown", "keydown"].forEach((name) => {
  elements.playerPanel?.addEventListener(name, (event) => {
    if (!state.hostPlaybackSession?.native || !isPlayerPanelFullscreen()) return;
    if (state.playerFullscreenInteraction?.allowsReveal(event)) {
      elements.playerPanel.classList.add("is-native-transport-revealed");
    }
  }, { capture: true, passive: true });
});
// Keyboard focus inside that transport keeps it visible; a clicked button does
// not pin it. Mark it here rather than with :has(:focus-visible), a relation
// the legacy WebView adapter cannot mirror.
function syncNativeTransportFocus() {
  const panel = elements.playerPanel;
  if (!panel) return;
  const active = document.activeElement;
  let keyboard = false;
  if (active?.closest?.(".presentation-host-controls") && panel.contains(active)) {
    try { keyboard = active.matches(":focus-visible"); } catch { keyboard = false; }
  }
  panel.classList.toggle("is-native-transport-focused", keyboard);
}
["focusin", "focusout", "keyup"].forEach((name) => {
  elements.playerPanel?.addEventListener(name, syncNativeTransportFocus, { passive: true });
});

elements.playerFullscreenButton?.addEventListener("click", async () => {
  setPlayerFullscreenRemotePinned(false);
  await togglePlayerFullscreen();
  renderPlayerFullscreenButton();
});

[
  elements.remoteUrlLink,
  elements.remotePopoverUrlLink,
  elements.playerFullscreenRemoteUrl,
].forEach((link) => link?.addEventListener("click", openRemoteAccessLink));

elements.presentationOutputButton?.addEventListener("click", toggleLocalPresentation);

elements.playerFrame?.addEventListener("click", (event) => {
  if (event.target.closest("button, input, select, textarea, a")) {
    return;
  }
  // A native stage passes pointer input through to the frame itself; a click
  // there toggles playback like a click on the WebView video.
  if (
    state.hostPlaybackSession?.native
    && (event.target === elements.playerFrame || event.target.closest(".native-video-stage"))
    && !isAndroidNativePlaybackRuntime()
  ) {
    queuePlayerFrameSingleClick();
    return;
  }
  if (!event.target.closest("video")) {
    return;
  }
  if (isAndroidNativePlaybackRuntime()) {
    // A tap reveals the native controls; it must not enqueue the desktop
    // playback toggle while the user is trying to grab the seekbar. Leave
    // default actions intact so native play/seek controls still work.
    clearPlayerFrameClickTimer();
    revealMountedPlayerControlsForUserInteraction(event);
    return;
  }
  const { video, audio } = activeLocalPlayerElements();
  const ios = globalThis.document?.documentElement?.dataset?.hostPlatform === "ios";
  if (ios || isTauriWebKitRuntime()) {
    clearPlayerFrameClickTimer();
    if (!ios && video && audio) {
      requestSplitPlaybackStartFromUserGesture(video, audio, "tauri-video-click-start-intent");
    }
    revealMountedPlayerControlsForUserInteraction(event);
    return;
  }
  if (
    video
    && audio
    && requestSplitPlaybackStartFromUserGesture(video, audio, "host-video-click-start-intent")
  ) {
    clearPlayerFrameClickTimer();
    revealMountedPlayerControlsForUserInteraction(event);
    return;
  }
  queuePlayerFrameSingleClick();
});

elements.playerFrame?.addEventListener("dblclick", (event) => {
  if (event.target.closest("button, input, select, textarea, a")) {
    return;
  }
  if (globalThis.document?.documentElement?.dataset?.hostPlatform === "ios") {
    event.preventDefault();
    clearPlayerFrameClickTimer();
    return;
  }
  if (isAndroidNativePlaybackRuntime()) {
    if (!event.target.closest("video")) return;
    event.preventDefault();
    clearPlayerFrameClickTimer();
    toggleMountedLocalPlayback();
    revealMountedPlayerControlsForUserInteraction(event);
    return;
  }
  handlePlayerFrameDoubleClick().catch(() => {});
});

elements.nextButton.addEventListener("click", async () => {
  try {
    await requestNextTrack();
  } catch (error) {
    setAppMessage(error.message, true);
  }
});

elements.queueCurrentRetry.addEventListener("click", async () => {
  const itemId = elements.queueCurrentRetry.dataset.id;
  const itemIncarnationId = elements.queueCurrentRetry.dataset.itemIncarnationId;
  if (!itemId || !itemIncarnationId) {
    return;
  }
  const button = elements.queueCurrentRetry;
  if (button.getAttribute("aria-busy") === "true") {
    return;
  }
  const originallyDisabled = button.disabled;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  try {
    const outcome = await apiPostExactStateCommand("/api/cache/retry", {
      item_id: itemId,
      expected_item_incarnation_id: itemIncarnationId,
      force: true,
    });
    render();
    if (outcome.commandApplied) {
      setAppMessage(t("cache.retryStarted"));
    }
  } catch (error) {
    setAppMessage(error.message, true);
  } finally {
    button.disabled = originallyDisabled;
    button.removeAttribute("aria-busy");
  }
});

// LEGACY: the online embed mode endpoint still exists server-side, but the
// frontend no longer exposes a switch into it.
elements.modeSwitch?.addEventListener("click", async (event) => {
  const button = event.target.closest("button");
  if (!button) {
    return;
  }
  try {
    await apiPostStateSnapshot("/api/mode", { mode: "local" });
    render();
  } catch (error) {
    setAppMessage(error.message, true);
  }
});

const languageSwitchGuard = window.BilikaraExportGuard.createExportGuard(
  elements.languageSwitch?.querySelectorAll("button[data-language]") || [],
);
elements.languageSwitch?.addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-language]");
  if (!button) {
    return;
  }
  try {
    await languageSwitchGuard.run(async () => {
      const language = window.BilikaraHostLanguage
        ? await window.BilikaraHostLanguage.save(button.dataset.language)
        : button.dataset.language;
      setLanguage(language);
    });
  } catch { setAppMessage(t("settings.languageSaveFailed"), true); }
});

elements.themeSwitch?.addEventListener("click", (event) => {
  const button = event.target.closest("button[data-theme]");
  if (!button) {
    return;
  }
  applyTheme(button.dataset.theme);
});

elements.cacheClearButton?.addEventListener("click", (event) => {
  event.stopPropagation();
  const point = anchorPointForEvent(event, elements.cacheClearButton);
  openConfirm({
    type: "clear-cache",
    message: t("service.clearCacheConfirm"),
    ...point,
  });
});

elements.dataResetButton?.addEventListener("click", (event) => {
  event.stopPropagation();
  const point = anchorPointForEvent(event, elements.dataResetButton);
  openConfirm({
    type: "reset-data",
    message: t("service.resetDataConfirm"),
    ...point,
  });
});

elements.currentCacheRetryButton?.addEventListener("click", async (event) => {
  event.stopPropagation();
  const button = elements.currentCacheRetryButton;
  if (button.getAttribute("aria-busy") === "true") {
    return;
  }
  const currentItem = state.data?.current_item;
  if (!currentItem?.id) {
    setAppMessage(t("service.noCurrentSong"), true);
    return;
  }
  const originallyDisabled = button.disabled;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  try {
    const outcome = await apiPostExactStateCommand("/api/cache/retry", {
      item_id: currentItem.id,
      expected_item_incarnation_id: currentItem.item_incarnation_id,
      force: true,
    });
    render();
    if (outcome.commandApplied) {
      setAppMessage(t("service.retryCurrentStarted"));
    }
  } catch (error) {
    setAppMessage(error.message, true);
    renderPlaybackRepairControls(state.data?.current_item);
  } finally {
    button.disabled = originallyDisabled;
    button.removeAttribute("aria-busy");
    renderPlaybackRepairControls(state.data?.current_item);
  }
});

elements.playerResetButton?.addEventListener("click", (event) => {
  event.stopPropagation();
  const point = anchorPointForEvent(event, elements.playerResetButton);
  openConfirm({
    type: "reset-player",
    message: t("service.resetPlayerConfirm"),
    ...point,
  });
});

elements.updateCheckButton?.addEventListener("click", async (event) => {
  event.stopPropagation();
  await checkAppUpdate(event);
});

elements.applicationRestartButton?.addEventListener("click", (event) => {
  event.stopPropagation();
  if (!syncApplicationRestartAvailability() || state.applicationRestartInFlight) {
    return;
  }
  const point = anchorPointForEvent(event, elements.applicationRestartButton);
  openConfirm({
    type: "restart-application",
    message: t("service.restartApplicationConfirm"),
    primaryLabel: t("service.restartApplication"),
    ...point,
    anchorElementId: "application-restart-button",
    anchorAlign: "end",
    anchorGap: 8,
  });
});

async function handleAudioVariantSelection(event) {
  const button = event.target.closest("button[data-variant-id]");
  if (!button || button.disabled || !state.data?.current_item) {
    return;
  }

  const currentItem = state.data.current_item;
  if (button.dataset.itemId !== currentItem.id) {
    return;
  }

  if (button.dataset.bound !== "true") {
    await window.BilikaraPartSelector.cacheAudio({
      item: currentItem, page: Number(button.dataset.page), snapshot: state.data,
      post: apiPostExactStateCommand,
      refresh: () => renderAudioVariantBar(state.data?.current_item, frontendPlaybackMode(state.data?.playback_mode)),
      reportError: message => setAppMessage(message, true),
    });
    return;
  }

  if (audioVariantSwitchLocked()) {
    return;
  }

  const nextVariantId = button.dataset.variantId || "";
  return selectHostAudioVariant(nextVariantId);
}

async function selectHostAudioVariant(nextVariantId) {
  const currentItem = state.data?.current_item;
  if (!currentItem || audioVariantSwitchLocked()) return;
  const selectedVariant = selectedAudioVariantForItem(currentItem);
  if (!nextVariantId || nextVariantId === selectedVariant?.id) {
    return;
  }

  const network = state.data?.media_output?.target === 'purek';
  if (network && ["switching", "pending", "file_required"].includes(state.data.media_output.audio_track_switch)) return;
  const playbackSession = state.hostPlaybackSession;
  const video = playbackSession?.video;
  if (
    !network && !isCurrentHostPlaybackSession(
      playbackSession,
      video,
      playbackSession?.audio,
    )
  ) {
    return;
  }
  state.audioVariantSwitchInFlight = true;
  state.audioVariantSwitchUnlockAt = Date.now() + audioVariantSwitchDebounceMs;
  renderAudioVariantBar(currentItem, frontendPlaybackMode(state.data?.playback_mode));
  const pendingRestore = network ? null : {
    itemId: currentItem.id,
    itemIncarnationId: currentItem.item_incarnation_id,
    variantId: nextVariantId,
    currentTime: video ? Number(video.currentTime || 0) : 0,
    // Buffering/clock recovery can hold video without changing play intent.
    wasPlaying: Boolean(playbackSession.logicalPlayIntent),
  };
  if (pendingRestore) state.pendingPlaybackRestore = pendingRestore;
  try {
    const outcome = await apiPostExactStateCommand("/api/player/audio-variant", {
      item_id: currentItem.id,
      variant_id: nextVariantId,
      expected_item_incarnation_id: currentItem.item_incarnation_id,
    });
    if (!outcome.commandApplied) {
      if (state.pendingPlaybackRestore === pendingRestore) {
        state.pendingPlaybackRestore = null;
      }
      state.audioVariantSwitchUnlockAt = 0;
    }
    render();
  } catch (error) {
    if (state.pendingPlaybackRestore === pendingRestore) {
      state.pendingPlaybackRestore = null;
    }
    setAppMessage(network ? window.BilikaraPartSelector.selectionError(error) : error.message, true);
  } finally {
    state.audioVariantSwitchInFlight = false;
    scheduleAudioVariantSwitchUnlock();
  }
}

elements.audioVariantBar.addEventListener("click", handleAudioVariantSelection);
elements.audioVariantPopover.addEventListener("click", handleAudioVariantSelection);

elements.audioVariantToggle?.addEventListener("click", () => {
  setAudioVariantPopoverOpen(!state.audioVariantBarExpanded);
});

elements.audioVariantBackdrop?.addEventListener("click", () => {
  setAudioVariantPopoverOpen(false, { restoreFocus: true });
});

elements.playlist.addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-action]");
  if (!button || button.disabled) {
    return;
  }
  if (button.dataset.action === "move-up" || button.dataset.action === "move-down") {
    event.stopPropagation();
    const itemId = button.dataset.id || "";
    const targetIndex = Number.parseInt(button.dataset.targetIndex || "", 10);
    const item = state.data?.playlist?.find((candidate) => candidate.id === itemId);
    if (!itemId || !Number.isInteger(targetIndex) || !item) {
      return;
    }
    const point = anchorPointForEvent(event, button);
    closeOpenMenus({ restoreFocus: false });
    openConfirm({
      type: "reorder-item",
      queueVersion: state.renderedQueue?.version,
      itemId,
      targetIndex,
      focusItemId: itemId,
      announcePosition: targetIndex + 1,
      x: point.x,
      y: point.y,
      message: t("remote.queueOrderMessage", {
        title: item.display_title || t("request.thisSong"),
        index: targetIndex + 1,
      }),
      primaryLabel: t("remote.queueOrderConfirm"),
    });
    elements.confirmCancel.focus({ preventScroll: true });
    return;
  }
  if (button.dataset.action === "remove") {
    event.stopPropagation();
    const point = anchorPointForEvent(event, button);
    closeOpenMenus({ restoreFocus: false });
    openConfirm({
      type: "remove-item",
      queueVersion: state.data?.queue_mutation_version >= 1 ? (state.renderedQueue?.version || state.data.queue_version) : undefined,
      itemId: button.dataset.id,
      message: t("list.removeConfirm"),
      x: point.x,
      y: point.y,
    });
    return;
  }
  await handlePlaylistAction(button);
});

elements.historyList.addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-action]");
  if (!button || button.dataset.action === "toggle-menu" || button.disabled) {
    return;
  }
  const action = button.dataset.action;
  const point = anchorPointForEvent(event, button);
  if (action === "history-remove") {
    const key = button.dataset.key || "";
    if (!key) {
      return;
    }
    closeOpenMenus();
    openConfirm({
      type: "remove-history",
      key,
      message: t("history.removeConfirm"),
      x: point.x,
      y: point.y,
    });
    return;
  }
  const url = button.dataset.url;
  if (!url) {
    return;
  }

  const prevText = button.textContent;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  button.textContent = t("search.adding");

  try {
    await handleAddByUrl(url, action === "history-next" ? "next" : "tail", point, "history");
  } finally {
    button.disabled = false;
    button.removeAttribute("aria-busy");
    button.textContent = prevText;
    closeOpenMenus({ restoreFocus: true });
  }
});

function cancelConfirm() {
  const intent = state.confirmIntent;
  closeConfirm();
  if (intent?.type === "reorder-item" && intent.focusItemId) {
    focusPlaylistItemMenuTrigger(intent.focusItemId);
  }
}
elements.confirmCancel.addEventListener("click", cancelConfirm);
elements.confirmClose?.addEventListener("click", cancelConfirm);

elements.confirmSource?.addEventListener("change", () => {
  updateConfirmHistoryExportSource();
});

elements.confirmPageSize?.addEventListener("change", () => {
  updateConfirmHistoryExportPageSize();
});

elements.confirmExportBackdrop?.addEventListener("pointerdown", event => {
  if (!mobileExportModalLease) return;
  event.stopPropagation();
  closeConfirm();
});
elements.confirmPopover?.addEventListener("keydown", event => {
  if (!mobileExportModalLease || event.key !== "Tab") return;
  const controls = [...elements.confirmPopover.querySelectorAll('button:not([disabled]), select:not([disabled]), input:not([disabled]), [tabindex="0"]')]
    .filter(node => node.getClientRects().length && getComputedStyle(node).visibility !== "hidden");
  const first = controls[0], last = controls[controls.length - 1];
  if (event.shiftKey && document.activeElement === first) {event.preventDefault();last?.focus();}
  else if (!event.shiftKey && document.activeElement === last) {event.preventDefault();first?.focus();}
});

elements.confirmSecondary?.addEventListener("click", async () => {
  const intent = state.confirmIntent;
  if (!intent) {
    return;
  }
  if (intent.type === "export-history") {
    await exportHistory("csv", selectedConfirmHistoryExportSource(intent), selectedConfirmHistoryExportPageSize(intent));
    return;
  }
});

elements.bindingModal?.addEventListener("keydown", (event) => {
  if (event.key !== "Tab") return;
  const focusable = [...elements.bindingModal.querySelectorAll(
    'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])',
  )].filter((element) => element.getClientRects().length && getComputedStyle(element).visibility !== "hidden");
  const first = focusable[0];
  const last = focusable[focusable.length - 1];
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault();
    last?.focus();
  } else if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault();
    first?.focus();
  }
});

elements.bindingModalClose?.addEventListener("click", () => {
  closeBindingModal();
});

elements.bindingModalCancel?.addEventListener("click", () => {
  closeBindingModal();
});

elements.bindingModalBackdrop?.addEventListener("click", () => {
  closeBindingModal();
});

elements.bindingModalConfirm?.addEventListener("click", async () => {
  await confirmBindingModal();
});

elements.gatchaFavlistModalClose?.addEventListener("click", () => {
  closeGatchaFavlistModal();
});

elements.gatchaFavlistModalCancel?.addEventListener("click", () => {
  closeGatchaFavlistModal();
});

elements.gatchaFavlistModalBackdrop?.addEventListener("click", () => {
  closeGatchaFavlistModal();
});

elements.gatchaFavlistModalConfirm?.addEventListener("click", async () => {
  await confirmGatchaFavlistModal();
});

elements.poolConfigModalClose?.addEventListener("click", () => {
  closePoolConfigModal();
});

elements.poolConfigModalCancel?.addEventListener("click", () => {
  closePoolConfigModal();
});

elements.poolConfigModalBackdrop?.addEventListener("click", () => {
  closePoolConfigModal();
});

elements.poolConfigScope?.addEventListener("change", ({ currentTarget }) => {
  capturePoolConfigDraftFromControls();
  window.BilikaraCatalogCategories.updatePoolVisibility(currentTarget, currentTarget.value);
});
elements.poolConfigWeightSlider?.addEventListener("input", () => {
  capturePoolConfigDraftFromControls();
  updatePoolConfigWeightLabel();
});

[elements.poolConfigUidOptions, elements.poolConfigFavlistOptions].forEach((list) => {
  list?.addEventListener("change", (event) => {
    if (event.target?.matches?.('input[type="checkbox"]')) {
      capturePoolConfigDraftFromControls();
      poolConfigSetMessage("");
    }
  });
});

elements.poolConfigModal?.addEventListener("keydown", (event) => {
  if (
    event.key !== "Tab"
    || state.confirmIntent
    || elements.poolConfigModal.classList.contains("hidden")
  ) {
    return;
  }
  const focusable = [...elements.poolConfigModal.querySelectorAll(
    'button:not(:disabled):not([hidden]), input:not(:disabled):not([hidden]), [tabindex]:not([tabindex="-1"]):not([hidden])',
  )].filter((element) => !element.closest("[hidden], [inert]"));
  if (!focusable.length) {
    return;
  }
  const first = focusable[0];
  const last = focusable[focusable.length - 1];
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault();
    last.focus({ preventScroll: true });
  } else if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault();
    first.focus({ preventScroll: true });
  }
});

elements.poolConfigModalReset?.addEventListener("click", () => {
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

elements.poolConfigModalSave?.addEventListener("click", async () => {
  await submitPoolConfigModal();
});

elements.developerModeTrigger?.addEventListener("click", () => {
  openBilikaraSecretModal();
});

elements.developerModeTrigger?.addEventListener("keydown", (event) => {
  if (event.key !== "Enter" && event.key !== " ") {
    return;
  }
  event.preventDefault();
  openBilikaraSecretModal();
});

elements.bilikaraSecretForm?.addEventListener("submit", async (event) => {
  event.preventDefault();
  await verifyBilikaraSecret();
});

elements.bilikaraSecretClose?.addEventListener("click", () => {
  closeBilikaraSecretModal();
});

elements.bilikaraSecretCancel?.addEventListener("click", () => {
  closeBilikaraSecretModal();
});

elements.bilikaraSecretBackdrop?.addEventListener("click", () => {
  closeBilikaraSecretModal();
});

document.addEventListener("click", handleDeveloperTagResetButtonClick);

elements.requestWorkspaceExpand?.addEventListener("click", openExpandedRequestWorkspace);
elements.requestWorkspaceCollapse?.addEventListener("click", () => closeExpandedRequestWorkspace());
elements.requestWorkspaceModalBackdrop?.addEventListener("click", () => closeExpandedRequestWorkspace());
elements.requestWorkspaceModal?.addEventListener("keydown", event => {
  trapDeveloperDialogFocus(event, elements.requestWorkspaceModal);
});
elements.developerTagResetModal?.addEventListener("keydown", event => {
  if (elements.developerTagResetModal.classList.contains("hidden")) return;
  trapDeveloperDialogFocus(event, elements.developerTagResetModal);
  if (event.key !== "Enter" || event.isComposing || event.keyCode === 229 || event.repeat
    || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey
    || !["reject-entry", "reject-page"].includes(state.developerTagResetAction)) return;
  const button = event.target.closest?.("button");
  if (button && button !== elements.developerTagResetConfirm) return;
  event.preventDefault();
  event.stopPropagation();
  if (!elements.developerTagResetConfirm.disabled) void confirmDeveloperAction();
});
document.addEventListener("bilikara:i18n", () => {
  if (state.developerTagResetItem && !state.developerTagResetSaving) renderDeveloperTagResetModal();
});

elements.developerTagResetClose?.addEventListener("click", () => {
  closeDeveloperTagResetModal();
});

elements.developerTagResetCancel?.addEventListener("click", () => {
  closeDeveloperTagResetModal();
});

elements.developerTagResetBackdrop?.addEventListener("click", () => {
  closeDeveloperTagResetModal();
});

elements.developerTagResetConfirm?.addEventListener("click", async () => {
  await confirmDeveloperAction();
});

elements.developerTagResetDeleteMid?.addEventListener("click", async () => {
  await confirmDeveloperDeleteMid();
});

elements.confirmOk.addEventListener("click", async () => {
  const intent = state.confirmIntent;
  if (!intent || elements.confirmOk.disabled) {
    return;
  }

  const prevOkText = elements.confirmOk.textContent;
  elements.confirmOk.disabled = true;
  elements.confirmOk.setAttribute("aria-busy", "true");
  elements.confirmOk.textContent = t("gatcha.adding") || "处理中…";

  if (elements.confirmSecondary) {
    elements.confirmSecondary.disabled = true;
    elements.confirmSecondary.setAttribute("aria-busy", "true");
  }

  let keepBusyUntilApplicationExit = false;
  try {
    if (intent.type === "remove-sources") {
      const pending = intent.sourceEditor.confirmRemoval(intent.captured);
      closeConfirm();
      await pending;
      return;
    }
    if (intent.type === "clear-playlist") {
      await clearPlaylist(intent.queueVersion);
      return;
    }
    if (intent.type === "clear-history") {
      await clearHistory();
      return;
    }
    if (intent.type === "export-history") {
      await exportHistory("image", selectedConfirmHistoryExportSource(intent), selectedConfirmHistoryExportPageSize(intent));
      return;
    }
    if (intent.type === "reset-data") {
      await resetRuntimeData();
      return;
    }
    if (intent.type === "clear-cache") {
      await clearMediaCache();
      return;
    }
    if (intent.type === "reset-player") {
      await resetPlayerState();
      return;
    }
    if (intent.type === "install-app-update") {
      await installAppUpdate(Boolean(intent.includePreview));
      return;
    }
    if (intent.type === "restart-application") {
      keepBusyUntilApplicationExit = await restartApplication();
      return;
    }
    if (intent.type === "prepare-download-source") {
      await prepareDownloadSourceAndApply(intent);
      return;
    }
    if (intent.type === "open-release" && intent.releaseUrl) {
      const releaseUrl = safeHttpUrl(intent.releaseUrl);
      if (!releaseUrl) {
        throw new Error(t("service.updateReleaseUrlInvalid"));
      }
      openExternalUrl(releaseUrl);
      closeConfirm();
      setAppMessage(t("service.openedReleases"));
      return;
    }
    if (intent.type === "remove-item" && intent.itemId) {
      await apiPostStateSnapshot("/api/playlist/remove", { item_id: intent.itemId,
        ...(intent.queueVersion ? { expected_queue_version: intent.queueVersion } : {}),
      });
      closeConfirm();
      setAppMessage(t("list.removedSong"));
      render();
      return;
    }
    if (intent.type === "remove-history" && intent.key) {
      await apiPostStateSnapshot("/api/history/remove", { key: intent.key });
      closeConfirm();
      setAppMessage(t("history.removed"));
      render();
      return;
    }
    if (intent.type === "reorder-item" && intent.itemId && Number.isInteger(intent.targetIndex)) {
      const accepted = await reorderPlaylist(intent.itemId, intent.targetIndex, intent.queueVersion);
      closeConfirm();
      if (intent.focusItemId) {
        focusPlaylistItemMenuTrigger(intent.focusItemId);
      }
      if (accepted) {
        setAppMessage(intent.announcePosition
          ? t("list.movedPosition", { index: intent.announcePosition })
          : t("remote.queueOrderUpdated"));
      }
      return;
    }
    if (intent.type === "gatcha-uid-add" && intent.uid) {
      await confirmGatchaUidAdd(intent);
      return;
    }
    if (intent.type === "duplicate-add" && intent.url) {
      const source = intent.source || "request-form";
      const accepted = await submitAddRequest(intent.url, intent.position || "tail", {
        requesterName: intent.requesterName || selectedRequesterName(),
        allowRepeat: true,
        selectedVideoPage: Number.isInteger(intent.selectedVideoPage) ? intent.selectedVideoPage : undefined,
        selectedAudioPages: Array.isArray(intent.selectedAudioPages) ? intent.selectedAudioPages : undefined,
      });
      if (!accepted && source === "gatcha") {
        setRequestActionMessage(t("error.requestFailed"), true);
        return;
      }
      closeConfirm({ restoreFocus: source !== "gatcha" });
      if (intent.originatedFromDetail) {
        if (typeof searchDetailController !== "undefined") searchDetailController?.close({ immediate: true });
      }
      if (source !== "gatcha") {
        if (!intent.preserveInput) {
          elements.urlInput.value = "";
        } else {
          elements.urlInput.value = "";
        }
      }
      const message = intent.position === "next" ? t("request.confirmedNext") : t("request.confirmedTail");
      setRequestActionMessage(message);
      if (source === "gatcha") {
        clearAcceptedGatchaCandidate();
      }
      render();
    }
  } catch (error) {
    if (intent?.type === "duplicate-add") {
      setRequestActionMessage(error.message, true);
    } else {
      setAppMessage(error.message, true);
    }
  } finally {
    if (!keepBusyUntilApplicationExit) {
      elements.confirmOk.disabled = false;
      elements.confirmOk.removeAttribute("aria-busy");
      elements.confirmOk.textContent = prevOkText;
      if (elements.confirmSecondary) {
        elements.confirmSecondary.disabled = false;
        elements.confirmSecondary.removeAttribute("aria-busy");
      }
    }
  }
});

// Dismiss before the next action's click, so opening clicks need no permanent
// exceptions for entire forms or lists. Do not steal focus from the new target.
document.addEventListener("pointerdown", (event) => {
  if (state.confirmIntent && !event.target.closest("#confirm-popover")) {
    closeConfirm({ restoreFocus: false });
  }
});

document.addEventListener("click", (event) => {
  if (event.target.closest("#confirm-popover")) return;

  if (!event.target.closest(".cache-contextual-info-region")) {
    closeCacheAdvancedInfo();
  }

  const clickedInsideRemoteQr = Boolean(event.target.closest("#remote-mini-control"));
  if (state.remoteQrPinned && !clickedInsideRemoteQr) {
    setRemoteQrPinned(false);
  }

  const clickedInsideFullscreenRemote = Boolean(
    event.target.closest("#player-fullscreen-control"),
  );
  if (state.playerFullscreenRemotePinned && !clickedInsideFullscreenRemote) {
    setPlayerFullscreenRemotePinned(false);
  }

  if (
    state.cacheSettingsOpen
    && !event.target.closest("#cache-settings")
  ) {
    state.cacheSettingsOpen = false;
    syncCachePanelVisibility();
  }

  const presentationClickPath = typeof event.composedPath === "function" ? event.composedPath() : [];
  const clickedInsidePresentationSettings = presentationClickPath.includes(
    elements.presentationSettings,
  ) || Boolean(event.target.closest("#presentation-settings"));
  if (state.presentationSettingsOpen && !clickedInsidePresentationSettings) {
    state.presentationSettingsOpen = false;
    syncPresentationPanelVisibility();
  }
});

document.addEventListener("click", (event) => {
  const toggle = event.target.closest('[data-action="toggle-menu"]');
  if (toggle) {
    const wrap = toggle.closest(".song-actions-wrap, .history-actions-wrap");
    const menu = wrap?.querySelector(".menu-content");
    if (menu) {
      const isHidden = toggle.getAttribute("aria-expanded") !== "true";
      closeOpenMenus({ restoreFocus: false });
      if (isHidden) {
        setRowMenuVisible(menu, true);
        toggle.setAttribute("aria-expanded", "true");
        state.openRowMenuTrigger = toggle;
        menu.querySelector("button:not(:disabled)")?.focus({ preventScroll: true });
      } else {
        toggle.focus({ preventScroll: true });
      }
      event.stopPropagation();
      return;
    }
  }

  // Close menus if clicking outside
  if (!event.target.closest(".menu-content")) {
    closeOpenMenus({ restoreFocus: true });
  }
});

document.addEventListener("keydown", (event) => {
  if (!event.altKey && !event.ctrlKey && !event.metaKey) {
    document.documentElement.dataset.hostInputModality = "keyboard";
  }
  if (event.key !== "Escape") {
    return;
  }
  if (state.confirmIntent) {
    closeConfirm();
    event.preventDefault();
    return;
  }
  if (closeHighestRequestTaskLayerForEscape()) {
    event.preventDefault();
    return;
  }
  if (searchDetailController?.isOpen?.()) {
    searchDetailController.close({ reason: "escape" });
    event.preventDefault();
    return;
  }
  if (state.audioVariantBarExpanded) {
    setAudioVariantPopoverOpen(false, { restoreFocus: true });
    event.preventDefault();
    return;
  }
  if (closeOrdinaryPopoverForEscape()) {
    event.preventDefault();
    return;
  }
  if (state.stageControlTrayOpen && !stageControlsAreInline()) {
    setStageControlTrayOpen(false, { restoreFocus: true });
    event.preventDefault();
    return;
  }
  if (!isPlayerPanelFullscreen() && [...sourceRemovalEditors.values()].some(editor => editor?.handleEscape())) {
    event.preventDefault();
    event.stopImmediatePropagation();
    return;
  }
  if (!isPlayerPanelFullscreen() && closeHostWorkspaceOverlay()) {
    event.preventDefault();
    return;
  }
  if (closeOpenMenus({ restoreFocus: true })) {
    event.preventDefault();
    return;
  }
  handleNativePlayerFullscreenEscape(event);
});

function resumeForegroundAudioOutput(video, audio, {renew = false} = {}) {
  const session = state.hostPlaybackSession;
  const context = state.audioContext;
  if (!isActiveSplitPlayer(video, audio) || !audio.bilikaraPitchSource || !context
    || !["suspended", "interrupted"].includes(context.state)) return false;
  if (session.foregroundRecovery && !renew) return true;
  const finish = () => {
    if (session.foregroundRecovery !== recovery) return;
    session.foregroundRecovery = null;
    if (!isCurrentHostPlaybackSession(session, video, audio) || document.visibilityState !== "visible"
      || !session.logicalPlayIntent || !state.localShouldBePlaying) return;
    if (context.state === "running") {
      if (!video.paused && !audio.paused && !video.seeking && !audio.seeking && !session.seekSettling) {
        setSplitPlaybackStartState("established", video, audio);
      }
      updateSplitPlaybackStartOverlay(video, audio);
      syncSplitPlayer(video, audio, currentAvOffsetSeconds(), true);
    } else {
      state.localAudioPlaybackBlocked = true;
      setSplitPlaybackStartState("needs-user-gesture", video, audio);
    }
  };
  let attempt;
  try { attempt = context.resume(); } catch { attempt = Promise.resolve(); }
  const recovery = Promise.resolve(attempt).then(finish, finish);
  // A user gesture supersedes an indefinitely pending automatic resume. Its
  // old callback cannot own this newer lease, intent, or mounted media pair.
  session.foregroundRecovery = recovery;
  updateSplitPlaybackStartOverlay(video, audio);
  return true;
}

document.addEventListener("visibilitychange", () => {
  if(document.visibilityState==='visible'&&state.hasValidStateResponse&&isWebKitPlaybackRuntime())void pollHostState({replace:true});
  if (document.visibilityState !== "visible") resetMobileLogoutConfirmation();
  if(holdLocalPlaybackForNetworkOutput())return;
  if (window.BilikaraAndroidPlayback?.visibilityChanged()) return;
  if (
    !state.localShouldBePlaying
    || shouldHoldCurrentItemForTransition(state.data?.current_item)
  ) {
    return;
  }
  const { video, audio } = activeLocalPlayerElements();
  const primaryVideo = video || activePrimaryVideoElement();
  if (video && audio) {
    if (document.visibilityState === "visible") resumeForegroundAudioOutput(video, audio);
    syncSplitPlayer(video, audio, currentAvOffsetSeconds(), true);
  } else if (primaryVideo) {
    primaryVideo.play().catch(() => {});
  }
});

function handleFullscreenChange() {
  const isFullscreen = isPlayerPanelFullscreen();
  fullscreenControlHover.reset();
  hideMountedPlayerControls();
  state.playerFullscreenInteraction?.sync();
  if (!isFullscreen) {
    setPlayerFullscreenRemotePinned(false);
    hideFullscreenRequestToast();
    state.presentationFeedbackView?.hide();
    state.presentationActionFeedback = null;
    if (hasLocalAdvanceDelayOverlay()) {
      updateLocalAdvanceDelayOverlay();
    } else {
      hidePlayerDelayOverlay();
    }
  }
  renderPlayerFullscreenButton();
  renderCurrentPresentationScene();
}

document.addEventListener("fullscreenchange", handleFullscreenChange);
document.addEventListener("webkitfullscreenchange", handleFullscreenChange);

async function deferCurrentSong(payload) {
  state.immediateDeferTransition = payload;
  try {
    return await apiPostStateSnapshot("/api/playlist/defer-current", payload);
  } finally {
    if (state.immediateDeferTransition === payload) state.immediateDeferTransition = null;
  }
}

currentQueueDefer = window.BilikaraQueueDefer?.mount({
  handle: elements.queueCurrentProgressBadge,
  card: elements.queueCurrent,
  list: elements.playlist,
  getSnapshot: () => state.data,
  submit: deferCurrentSong,
  started: () => closeCacheAdvancedInfo(),
  changed: () => { render(); setFormMessage(t("queue.deferred")); },
  failed: error => {
    render();
    setFormMessage(error.code === "defer_current_conflict" ? t("queue.deferConflict") : error.message, true);
  },
});

elements.playlist.addEventListener("dragstart", (event) => {
  const item = event.target.closest(".song-item");
  if (!item) {
    return;
  }
  const dragHandle = event.target.closest("[data-drag-handle]");
  if (!dragHandle || event.target.closest("button")) {
    event.preventDefault();
    return;
  }

  state.dragItemId = item.dataset.id || "";
  state.dragQueue = state.renderedQueue;
  state.dragTargetId = "";
  state.dragTargetAfter = false;

  if (event.dataTransfer) {
    event.dataTransfer.effectAllowed = "move";
    event.dataTransfer.setData("text/plain", state.dragItemId);
    if (typeof event.dataTransfer.setDragImage === "function") {
      const rect = item.getBoundingClientRect();
      event.dataTransfer.setDragImage(
        item,
        Math.max(0, event.clientX - rect.left),
        Math.max(0, event.clientY - rect.top),
      );
    }
  }

  syncDropIndicators();
});

elements.playlist.addEventListener("dragover", (event) => {
  if (!state.dragItemId) {
    return;
  }
  event.preventDefault();

  const targetItem = event.target.closest(".song-item");
  if (!targetItem || targetItem.dataset.id === state.dragItemId) {
    state.dragTargetId = "";
    state.dragTargetAfter = false;
    syncDropIndicators();
    return;
  }

  const rect = targetItem.getBoundingClientRect();
  state.dragTargetId = targetItem.dataset.id || "";
  state.dragTargetAfter = event.clientY >= rect.top + rect.height / 2;
  syncDropIndicators();
});

elements.playlist.addEventListener("dragleave", (event) => {
  if (!state.dragItemId) {
    return;
  }
  if (!elements.playlist.contains(event.relatedTarget)) {
    state.dragTargetId = "";
    state.dragTargetAfter = false;
    syncDropIndicators();
  }
});

elements.playlist.addEventListener("dragend", () => {
  clearDragState();
  render();
});

elements.playlist.addEventListener("drop", async (event) => {
  if (!state.dragItemId || !state.data?.playlist?.length) {
    return;
  }
  event.preventDefault();

  const draggedId = state.dragItemId;
  const playlist = state.dragQueue?.playlist || [];
  const queueVersion = state.dragQueue?.version || "";
  const sourceIndex = playlist.findIndex((item) => item.id === draggedId);
  if (sourceIndex === -1 || !state.dragTargetId) {
    clearDragState();
    render();
    return;
  }

  let targetIndex = sourceIndex;
  const hoverIndex = playlist.findIndex((item) => item.id === state.dragTargetId);
  if (hoverIndex !== -1) {
    targetIndex = hoverIndex + (state.dragTargetAfter ? 1 : 0);
    if (sourceIndex < targetIndex) {
      targetIndex -= 1;
    }
  }

  targetIndex = Math.max(0, Math.min(targetIndex, playlist.length - 1));
  clearDragState();

  if (targetIndex === sourceIndex) {
    render();
    return;
  }

  const draggedItem = playlist[sourceIndex];
  const point = anchorPointForEvent(event, elements.playlist);
  openConfirm({
    type: "reorder-item",
    queueVersion,
    itemId: draggedId,
    targetIndex,
    x: point.x,
    y: point.y,
    message: t("remote.queueOrderMessage", {
      title: draggedItem?.display_title || t("request.thisSong"),
      index: targetIndex + 1,
    }),
    primaryLabel: t("remote.queueOrderConfirm"),
  });
  render();
});

elements.gatchaButton.addEventListener("click", handleGatchaDraw);
elements.gatchaRetryButton.addEventListener("click", handleGatchaDraw);

document.addEventListener("click", async (event) => {
  const root = state.ratingPromptElement;
  if (!root || !root.contains(event.target)) {
    return;
  }
  const bilibiliLink = event.target.closest('.rating-link');
  if (bilibiliLink) {
    event.preventDefault();
    void openBilibiliVideo(bilibiliLink.href, bilibiliLink);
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
    state.ratingPromptScore = Math.max(1, Math.min(5, Number(scoreButton.dataset.ratingScore || "5")));
    state.ratingPromptScoreDirty = true;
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
      await addGatchaUid(uid);
      setAppMessage(t("rating.addedUp"));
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

elements.openRatingButton?.addEventListener("click", () => {
  openRatingPrompt(state.data?.current_item, { manual: true });
});

function handleRatingFullscreenChange() {
  if (fullscreenElement()) {
    return;
  }
  const currentItem = state.data?.current_item;
  const video = elements.playerFrame?.querySelector?.('video[data-player-role="video"]');
  if (currentItem && video) {
    maybeShowRatingPromptForProgress(currentItem, video.currentTime, video.duration);
  }
}

document.addEventListener("fullscreenchange", handleRatingFullscreenChange);
document.addEventListener("webkitfullscreenchange", handleRatingFullscreenChange);

elements.requesterSelect?.addEventListener("change", handleRequesterSelectionChange);

elements.requesterEmptyButton?.addEventListener("click", () => {
  activateHostWorkspace("users", { inputOrigin: "pointer" });
  window.requestAnimationFrame(() => {
    elements.sessionUserInput?.focus({ preventScroll: true });
  });
});

elements.requestSubviewButtons?.forEach((button) => {
  button.addEventListener("click", () => activateRequestSubview(button.dataset.requestView));
  button.addEventListener("keydown", (event) => {
    handleHorizontalTabKeydown(event, ["quick", "search", "discover", "sources"], activateRequestSubview);
  });
});

elements.searchModeButtons?.forEach((button) => {
  button.addEventListener("click", () => activateSearchMode(button.dataset.searchMode));
  button.addEventListener("keydown", (event) => {
    handleHorizontalTabKeydown(event, ["shared", "local"], activateSearchMode);
  });
});

elements.discoverModeButtons?.forEach((button) => {
  button.addEventListener("click", () => activateDiscoverMode(button.dataset.discoverMode));
  button.addEventListener("keydown", (event) => {
    handleHorizontalTabKeydown(event, ["categories", "name", "artist"], activateDiscoverMode);
  });
});

elements.sourcesModeButtons?.forEach((button) => {
  button.addEventListener("click", () => activateSourcesMode(button.dataset.sourcesMode));
  button.addEventListener("keydown", (event) => {
    handleHorizontalTabKeydown(event, ["uids", "favorites"], activateSourcesMode);
  });
});

elements.catalogToolButtons?.forEach((button) => {
  button.addEventListener("click", () => {
    if (!state.developerMode) {
      return;
    }
    const tool = String(button.dataset.catalogTool || "");
    if (!["review", "blacklist", "maintenance"].includes(tool)) {
      return;
    }
    closeRequestDetailForNavigation();
    rememberRequestScrollPosition();
    state.catalogAdvancedTool = tool;
    elements.catalogAdvancedMenu?.removeAttribute("open");
    syncDiscoverModeSelection();
    if (tool === "maintenance") {
      renderMaintenanceView();
    } else if (tool === "blacklist") {
      state.blacklistLoaded || state.blacklistLoading
        ? renderBlacklistView()
        : loadBlacklistItems({ force: true, offset: 0 });
    } else {
      state.pendingReviewAttempted || state.pendingReviewLoading
        ? renderPendingReviewView()
        : loadPendingReviewItems();
    }
  });
});

elements.catalogAdvancedBack?.addEventListener("click", () => {
  state.catalogAdvancedTool = "";
  syncDiscoverModeSelection();
  restoreRequestScrollPosition();
  elements.catalogAdvancedMenu?.querySelector("summary")?.focus({ preventScroll: true });
});

async function runRequestBusyAction(button, loadingLabel, action) {
  if (!button || button.disabled) {
    return;
  }
  const wasDisabled = button.disabled;
  const originalLabel = button.getAttribute("aria-label");
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  button.setAttribute("aria-label", loadingLabel);
  try {
    await action();
  } finally {
    button.disabled = wasDisabled;
    button.removeAttribute("aria-busy");
    // Navigation already displays loading in the detail view. Retain the
    // card's name/count/avatar nodes and any newer accessible label.
    if (button.getAttribute("aria-label") === loadingLabel) {
      if (originalLabel === null) button.removeAttribute("aria-label");
      else button.setAttribute("aria-label", originalLabel);
    }
  }
}

elements.requestWorkspace?.addEventListener("submit", (event) => {
  const blacklistForm = event.target.closest("[data-blacklist-search]");
  if (blacklistForm && elements.requestWorkspace.contains(blacklistForm)) {
    event.preventDefault();
    const input = blacklistForm.querySelector("[data-blacklist-query]");
    loadBlacklistItems({ force: true, query: input?.value || "", offset: 0 });
    return;
  }
  const categoryForm = event.target.closest("[data-category-browse-search]");
  if (categoryForm && elements.requestWorkspace.contains(categoryForm)) {
    event.preventDefault();
    const input = categoryForm.querySelector("[data-category-browse-query]");
    loadCategoryBrowse({
      query: input?.value || "",
      append: false,
    });
    return;
  }
  const form = event.target.closest("[data-d1-browse-search]");
  if (!form || !elements.requestWorkspace.contains(form)) {
    return;
  }
  event.preventDefault();
  if (state.d1BrowseLoading) {
    return;
  }
  const input = form.querySelector("[data-d1-browse-query]");
  if (state.d1BrowseLevel === "alphabet") {
    if (input) {
      input.value = "";
    }
    state.d1BrowseQuery = "";
    state.d1BrowseTag = "";
    state.d1BrowseLocale = "";
    state.d1BrowseData = null;
    renderD1BrowseView();
    return;
  }
  if (state.d1BrowseLevel === "items") {
    loadD1Browse({
      kind: state.d1BrowseKind || "name",
      letter: state.d1BrowseLetter,
      query: input?.value || "",
      tag: state.d1BrowseTag,
      locale: state.d1BrowseLocale,
    });
    return;
  }
  loadD1Browse({
    kind: state.d1BrowseKind || "name",
    letter: state.d1BrowseLetter,
    query: input?.value || "",
    tag: "",
    locale: "",
  });
});

elements.requestWorkspace?.addEventListener("click", (event) => {
  const maintenanceButton = event.target.closest("[data-maintenance-job]");
  if (maintenanceButton && elements.requestWorkspace.contains(maintenanceButton)) {
    void triggerMaintenanceJob(maintenanceButton.dataset.maintenanceJob || "");
    return;
  }
  const blacklistRefreshButton = event.target.closest("[data-blacklist-refresh]");
  if (blacklistRefreshButton && elements.requestWorkspace.contains(blacklistRefreshButton)) {
    loadBlacklistItems({ force: true });
    return;
  }
  const blacklistPreviousButton = event.target.closest("[data-blacklist-previous]");
  if (blacklistPreviousButton && elements.requestWorkspace.contains(blacklistPreviousButton)) {
    loadBlacklistItems({
      force: true,
      offset: Math.max(0, state.blacklistOffset - state.blacklistLimit),
    });
    return;
  }
  const blacklistNextButton = event.target.closest("[data-blacklist-next]");
  if (blacklistNextButton && elements.requestWorkspace.contains(blacklistNextButton)) {
    loadBlacklistItems({
      force: true,
      offset: state.blacklistOffset + state.blacklistLimit,
    });
    return;
  }
  const reviewApproveButton = event.target.closest("[data-pending-review-approve]");
  if (reviewApproveButton && elements.requestWorkspace.contains(reviewApproveButton)) {
    approvePendingReviewVisibleItems();
    return;
  }
  const reviewRejectButton = event.target.closest("[data-pending-review-reject]");
  if (reviewRejectButton && elements.requestWorkspace.contains(reviewRejectButton)) {
    openPendingReviewRejectModal();
    return;
  }
  const categoryBackButton = event.target.closest("[data-category-browse-back]");
  if (categoryBackButton && elements.requestWorkspace.contains(categoryBackButton)) {
    rememberDiscoverHierarchyScrollPosition(activeRequestScrollOwner(), "categories");
    state.categoryBrowseSeq += 1;
    state.categoryBrowseLoading = false;
    state.categoryBrowseLevel = "home";
    renderCategoryBrowseView();
    restoreRequestScrollPosition();
    return;
  }
  const categoryButton = event.target.closest("[data-category-id]");
  if (categoryButton && elements.requestWorkspace.contains(categoryButton)) {
    const categoryId = String(categoryButton.dataset.categoryId || "");
    rememberDiscoverHierarchyScrollPosition(activeRequestScrollOwner(), "categories");
    if (categoryId === state.categoryBrowseSelectedId && state.categoryBrowseLoaded) {
      state.categoryBrowseLevel = "detail";
      renderCategoryBrowseView();
      restoreRequestScrollPosition();
      return;
    }
    loadCategoryBrowse({
      categoryId,
      query: "",
      append: false,
    });
    return;
  }
  const backButton = event.target.closest("[data-d1-browse-back]");
  if (backButton && elements.requestWorkspace.contains(backButton)) {
    const kind = state.d1BrowseKind || "name";
    const mode = d1BrowseModeState(kind);
    rememberDiscoverHierarchyScrollPosition(activeRequestScrollOwner(), kind);
    mode.seq += 1;
    mode.loading = false;
    mode.level = state.d1BrowseLevel === "items" ? "tags" : "alphabet";
    restoreD1BrowseMode(kind);
    state.d1BrowseData = mode.level === "items" ? mode.itemData : mode.tagData;
    renderD1BrowseView();
    restoreRequestScrollPosition();
    return;
  }
  const letterButton = event.target.closest("[data-letter]");
  if (letterButton && elements.requestWorkspace.contains(letterButton)) {
    if (["android", "ios"].includes(document.documentElement.dataset.hostPlatform)) {
      if (document.activeElement?.matches("input, textarea, [contenteditable='true']")) document.activeElement.blur();
    }
    const kind = state.d1BrowseKind || "name";
    const mode = d1BrowseModeState(kind);
    const letter = String(letterButton.dataset.letter || "");
    rememberDiscoverHierarchyScrollPosition(activeRequestScrollOwner(), kind);
    if (mode.letter === letter && mode.tagData) {
      mode.level = "tags";
      restoreD1BrowseMode(kind);
      state.d1BrowseData = mode.tagData;
      renderD1BrowseView();
      restoreRequestScrollPosition();
      return;
    }
    mode.scrollPositions.tags = 0;
    mode.scrollPositions.items = 0;
    loadD1Browse({
      kind,
      letter,
      query: "",
      tag: "",
      locale: "",
    });
    return;
  }
  const tagButton = event.target.closest("[data-tag]");
  if (tagButton && elements.requestWorkspace.contains(tagButton)) {
    const kind = state.d1BrowseKind || "name";
    const mode = d1BrowseModeState(kind);
    const tag = String(tagButton.dataset.tag || "");
    const locale = String(tagButton.dataset.locale || "");
    rememberDiscoverHierarchyScrollPosition(activeRequestScrollOwner(), kind);
    if (mode.tag === tag && mode.locale === locale && mode.itemData) {
      mode.level = "items";
      restoreD1BrowseMode(kind);
      state.d1BrowseData = mode.itemData;
      renderD1BrowseView();
      restoreRequestScrollPosition();
      return;
    }
    mode.scrollPositions.items = 0;
    loadD1Browse({
      kind,
      letter: state.d1BrowseLetter,
      query: "",
      tag,
      locale,
    });
  }
});

elements.requestWorkspace?.addEventListener("click", async (event) => {
  const browseContainer = event.target.closest(
    "#request-discover-panel, #catalog-advanced-view",
  );
  if (!browseContainer || !elements.requestWorkspace.contains(browseContainer)) {
    return;
  }
  if (openSearchResultDetail(event, browseContainer, "discover")) {
    return;
  }
  const target = searchResultRequestTarget(event, browseContainer);
  if (!target?.url || (target.button && target.button.disabled)) {
    return;
  }
  let originalText = "";
  if (target.button) {
    target.button.disabled = true;
    target.button.setAttribute("aria-busy", "true");
    originalText = target.button.textContent;
    target.button.textContent = t("search.adding") || "添加中...";
  }
  try {
    await handleAddByUrl(target.url, "tail", anchorPointForEvent(event, target.anchor), "discover");
  } finally {
    if (target.button) {
      target.button.disabled = false;
      target.button.removeAttribute("aria-busy");
      target.button.textContent = originalText;
    }
  }
});

// Layout changes and script writes also emit scroll events. Only input in the
// active Discover scroller may update its navigation history or fetch more songs.
function bindDiscoverScroll(workspace) {
  if (!workspace) return;
  let gesture = null;
  function noteInput(event) {
    if (state.requestSubview !== "discover" || state.catalogAdvancedTool) return;
    const owner = activeRequestScrollOwner();
    if (!owner?.contains(event.target)) return;
    if (event.type === "keydown" && (event.defaultPrevented || event.target.closest("input, textarea, select, [contenteditable=true]")
      || !["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "].includes(event.key))) return;
    if (event.type === "pointerdown" || event.type === "pointermove") {
      if (event.pointerType === "touch" || !event.buttons || (event.type === "pointerdown" && event.target !== owner)) return;
    }
    const continuing = event.type === "pointermove" || event.type === "touchmove";
    if (!continuing || gesture?.owner !== owner) {
      gesture = {owner, restoreToken:state.requestScrollRestoreToken, expansion:state.requestWorkspaceExpansion,
        pointerId:null, touching:false, top:owner.scrollTop};
    }
    if (event.type === "pointerdown") gesture.pointerId = event.pointerId;
    if (event.type === "touchstart" || event.type === "touchmove") gesture.touching = true;
    gesture.until = performance.now() + 350;
  }
  for (const type of ["wheel", "touchstart", "touchmove", "pointerdown", "pointermove", "keydown"]) {
    workspace.addEventListener(type, noteInput, {passive:true});
  }
  // Native scrollbar thumbs can keep scrolling without sending pointermove.
  function releasePointer(event) {
    if (gesture?.pointerId !== event.pointerId) return;
    // The browser may deliver the last scroll event after the release.
    acceptScroll(gesture.owner);
    gesture = null;
  }
  window.addEventListener("pointerup", releasePointer, true);
  window.addEventListener("pointercancel", releasePointer, true);
  window.addEventListener("pointermove", event => {
    if (!event.buttons && gesture?.pointerId === event.pointerId) releasePointer(event);
  }, true);
  window.addEventListener("blur", () => { gesture = null; });
  window.addEventListener("touchend", event => {
    if (!gesture?.touching || event.touches.length) return;
    gesture.touching = false;
    gesture.until = performance.now() + 1500;
  }, {capture:true, passive:true});
  window.addEventListener("touchcancel", () => { if (gesture?.touching) gesture = null; }, true);
  function acceptScroll(target) {
    if (state.requestSubview !== "discover" || state.catalogAdvancedTool || state.requestScrollRestoring ||
        target !== gesture?.owner || target !== activeRequestScrollOwner() ||
        gesture.restoreToken !== state.requestScrollRestoreToken || gesture.expansion !== state.requestWorkspaceExpansion) return;
    const now = performance.now();
    if (gesture.pointerId === null && !gesture.touching && now > gesture.until) return;
    if (target.scrollTop === gesture.top) return;
    gesture.top = target.scrollTop;
    gesture.until = Math.max(gesture.until, now + 350);
    const mode = normalizeDiscoverMode(state.discoverMode);
    rememberDiscoverHierarchyScrollPosition(target, mode);
    if (mode === "categories" && state.categoryBrowseLevel === "detail" && !androidBrowseEnabled()) {
      maybeLoadMoreCategoryBrowse(target);
    }
  }
  workspace.addEventListener("scroll", event => acceptScroll(event.target), true);
  workspace.addEventListener("scrollend", event => {
    if (gesture?.owner === event.target && gesture.pointerId === null && !gesture.touching) gesture = null;
  }, true);
}
bindDiscoverScroll(elements.requestWorkspace);

elements.followUpGrid?.addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-uid]");
  if (!button || button.disabled) {
    return;
  }
  const uid = String(button.dataset.uid || "").trim();
  if (!uid) {
    return;
  }
  state.sourceParentScrollPositions.followed = Number(elements.sourcesFollowedScroll?.scrollTop || 0);
  state.followBrowseSelectedUid = uid;
  if (elements.followSearchQuery) {
    elements.followSearchQuery.value = "";
  }
  await runRequestBusyAction(
    button,
    t("follow.loadingItems"),
    () => loadFollowBrowse({ uid, query: "" }),
  );
  if (elements.followSongResults) {
    elements.followSongResults.scrollTop = state.sourceItemScrollPositions.followed;
  }
});

elements.followBrowseBack?.addEventListener("click", () => {
  state.sourceItemScrollPositions.followed = Number(elements.followSongResults?.scrollTop || 0);
  state.followBrowseSelectedUid = "";
  if (elements.followSearchQuery) {
    elements.followSearchQuery.value = "";
  }
  renderFollowBrowse();
  if (elements.sourcesFollowedScroll) {
    elements.sourcesFollowedScroll.scrollTop = state.sourceParentScrollPositions.followed;
  }
});

elements.followSearchForm?.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (state.followBrowseLoading) {
    return;
  }
  const query = String(elements.followSearchQuery?.value || "").trim();
  await loadFollowBrowse({
    uid: state.followBrowseSelectedUid,
    query,
    keepQuery: true,
  });
});

elements.followSongResults?.addEventListener("click", async (event) => {
  if (openSearchResultDetail(event, elements.followSongResults, "modalFollow")) {
    return;
  }
  const target = searchResultRequestTarget(event, elements.followSongResults);
  if (!target) {
    return;
  }
  if (!target.url || (target.button && target.button.disabled)) {
    return;
  }

  let originalText = "";
  if (target.button) {
    target.button.disabled = true;
    target.button.setAttribute("aria-busy", "true");
    originalText = target.button.textContent;
    target.button.textContent = t("search.adding") || "添加中...";
  }
  try {
    await handleAddByUrl(target.url, "tail", anchorPointForEvent(event, target.anchor), "modalFollow");
  } finally {
    if (target.button) {
      target.button.disabled = false;
      target.button.removeAttribute("aria-busy");
      target.button.textContent = originalText;
    }
  }
});

elements.favlistGrid?.addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-folder-id]");
  if (!button || button.disabled) {
    return;
  }
  const folderId = String(button.dataset.folderId || "").trim();
  if (!folderId) {
    return;
  }
  state.sourceParentScrollPositions.favorites = Number(elements.sourcesFavoritesScroll?.scrollTop || 0);
  state.favlistBrowseSelectedFolderId = folderId;
  if (elements.favlistSearchQuery) {
    elements.favlistSearchQuery.value = "";
  }
  await runRequestBusyAction(
    button,
    t("favlist.loadingItems"),
    () => loadFavlistBrowse({ folderId, query: "" }),
  );
  if (elements.favlistSongResults) {
    elements.favlistSongResults.scrollTop = state.sourceItemScrollPositions.favorites;
  }
});

elements.favlistBrowseBack?.addEventListener("click", () => {
  state.sourceItemScrollPositions.favorites = Number(elements.favlistSongResults?.scrollTop || 0);
  state.favlistBrowseSelectedFolderId = "";
  if (elements.favlistSearchQuery) {
    elements.favlistSearchQuery.value = "";
  }
  renderFavlistBrowse();
  if (elements.sourcesFavoritesScroll) {
    elements.sourcesFavoritesScroll.scrollTop = state.sourceParentScrollPositions.favorites;
  }
});

elements.favlistSearchForm?.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (state.favlistBrowseLoading) {
    return;
  }
  const query = String(elements.favlistSearchQuery?.value || "").trim();
  await loadFavlistBrowse({
    folderId: state.favlistBrowseSelectedFolderId,
    query,
    keepQuery: true,
  });
});

elements.favlistSongResults?.addEventListener("click", async (event) => {
  if (openSearchResultDetail(event, elements.favlistSongResults, "modalFavlist")) {
    return;
  }
  const target = searchResultRequestTarget(event, elements.favlistSongResults);
  if (!target) {
    return;
  }
  if (!target.url || (target.button && target.button.disabled)) {
    return;
  }

  let originalText = "";
  if (target.button) {
    target.button.disabled = true;
    target.button.setAttribute("aria-busy", "true");
    originalText = target.button.textContent;
    target.button.textContent = t("search.adding") || "添加中...";
  }
  try {
    await handleAddByUrl(target.url, "tail", anchorPointForEvent(event, target.anchor), "modalFavlist");
  } finally {
    if (target.button) {
      target.button.disabled = false;
      target.button.removeAttribute("aria-busy");
      target.button.textContent = originalText;
    }
  }
});

elements.sourcesFollowedScroll?.addEventListener("scroll", () => {
  if (state.followBrowseSelectedUid) {
    return;
  }
  state.sourceParentScrollPositions.followed = Number(elements.sourcesFollowedScroll.scrollTop || 0);
  state.requestScrollPositions.sources.uids = state.sourceParentScrollPositions.followed;
});

elements.followSongResults?.addEventListener("scroll", () => {
  if (!state.followBrowseSelectedUid) {
    return;
  }
  state.sourceItemScrollPositions.followed = Number(elements.followSongResults.scrollTop || 0);
  state.requestScrollPositions.sources.uids = state.sourceItemScrollPositions.followed;
});

elements.sourcesFavoritesScroll?.addEventListener("scroll", () => {
  if (state.favlistBrowseSelectedFolderId) return;
  state.sourceParentScrollPositions.favorites = Number(elements.sourcesFavoritesScroll.scrollTop || 0);
  state.requestScrollPositions.sources.favorites = state.sourceParentScrollPositions.favorites;
});
elements.favlistSongResults?.addEventListener("scroll", () => {
  if (!state.favlistBrowseSelectedFolderId) return;
  state.sourceItemScrollPositions.favorites = Number(elements.favlistSongResults.scrollTop || 0);
  state.requestScrollPositions.sources.favorites = state.sourceItemScrollPositions.favorites;
});

elements.gatchaStage?.addEventListener("scroll", () => {
  state.gatchaScrollTop = Math.max(0, Number(elements.gatchaStage.scrollTop || 0));
});

elements.gatchaPoolConfigToggle?.addEventListener("click", async () => {
  await openPoolConfigModal();
});

async function confirmGatchaCandidate(event = null) {
  event?.stopPropagation?.();
  if (!state.gatchaCandidate || state.gatchaRequestBusy) {
    return false;
  }

  const url = state.gatchaCandidate.url;
  const title = state.gatchaCandidate.title;
  const idleLabel = elements.gatchaConfirmButton.textContent;
  const requesterName = validatedRequesterNameForAdd(setGatchaMessage);
  if (!requesterName) {
    renderGatchaWorkspace();
    return false;
  }

  state.gatchaRequestBusy = true;
  setGatchaMessage(t("gatcha.nozomi"));
  renderGatchaWorkspace();
  try {
    const accepted = await submitAddRequest(url, "tail", { requesterName });
    if (!accepted) {
      setGatchaMessage("");
      setAppMessage(t("error.requestFailed"), true);
      return false;
    }
    setFormMessage(t("gatcha.requestSuccess", { title }));
    clearAcceptedGatchaCandidate();
    render();
    return true;
  } catch (error) {
    if (error.code === "manual_binding_required") {
      openBindingModal(
        {
          url,
          position: "tail",
          requesterName,
          preserveInput: false,
          source: "gatcha",
          title,
          focusElement: elements.gatchaConfirmButton,
        },
        error.payload?.binding,
      );
      return false;
    }
    if (error.code === "duplicate_session_request") {
      const point = anchorPointForEvent({}, elements.gatchaConfirmButton);
      openConfirm({
        type: "duplicate-add",
        url,
        position: "tail",
        requesterName,
        preserveInput: false,
        source: "gatcha",
        title,
        focusElement: elements.gatchaConfirmButton,
        message: duplicateConfirmMessage(
          error.payload?.duplicate_item,
          error.payload?.session_entry,
          error.payload?.active_item,
        ),
        x: point.x,
        y: point.y,
      });
      return false;
    }
    setGatchaMessage("");
    setAppMessage(error.message, true);
    return false;
  } finally {
    state.gatchaRequestBusy = false;
    renderGatchaWorkspace();
    elements.gatchaConfirmButton.textContent = idleLabel;
  }
}

elements.gatchaConfirmButton.addEventListener("click", confirmGatchaCandidate);

elements.modalFollowUidForm?.addEventListener("submit", async (event) => {
  event.preventDefault();
  await previewGatchaUidAddFromInput(elements.modalFollowUidInput, {
    messageTarget: "follow-modal",
    anchor: elements.modalAddFollowUidButton,
    event,
  });
});

elements.refreshGatchaCacheButton?.addEventListener("click", async () => {
  if (state.gatchaRefreshSaving) return;
  if (gatchaTaskBusy()) {
    setGatchaUidMessage(gatchaTaskBusyMessage(), true);
    renderGatchaUidFace();
    return;
  }
  state.gatchaRefreshSaving = true;
  renderGatchaUidFace();
  setGatchaUidInlineMessage(t("gatcha.refreshingBackground"));
  try {
    const result = await refreshGatchaCache();
    await fetchState();
    setGatchaUidMessage(result?.started === false ? t("gatcha.refreshAlreadyRunning") : t("gatcha.refreshStarted"));
  } catch (error) {
    setGatchaUidMessage(error.message, true);
  } finally {
    state.gatchaRefreshSaving = false;
    renderGatchaUidFace();
  }
});

elements.modalFavlistPullForm?.addEventListener("submit", async (event) => {
  event.preventDefault();
  await previewGatchaFavlistFromInput(elements.modalFavlistUidInput, {
    messageTarget: "favlist-modal",
    modalSource: "favlist-modal",
  });
});


// The existing restore path keeps the returning song paused at the position
// confirmed before Remote mode. It applies only when Rust restarts the same
// queue item and audio variant (a restarted checkpoint gives that item a new
// incarnation, so the claim checks the newly accepted program instead);
// otherwise the position is discarded and the song stays paused at its start.
function remoteModeReturnRestore(returning) {
  const resume = returning?.resume;
  if (!returning?.returnId || !resume || !returning.pausedItem || resume.itemId !== returning.pausedItem) return null;
  if (typeof resume.variantId !== "string" || !resume.variantId) return null;
  const time = resume.currentTime === null ? 0 : Number(resume.currentTime);
  if (!Number.isFinite(time) || time < 0) return null;
  // The reopened checkpoint gives this queue item a new incarnation; the
  // return restore therefore names the stable item and variant (see claim).
  return {itemId: resume.itemId, variantId: resume.variantId, currentTime: time,
    wasPlaying: false, remoteReturn: true};
}

async function readRemoteModeStartup() {
  const mode = window.BilikaraAndroidPlatform?.remoteMode;
  if (!mode?.awaitingStartup) return;
  const returning = await mode.startup();
  if (!mode.awaitingStartup) return;
  // Only an active return (a valid returnId) holds a song paused; residue
  // from an abandoned Remote session must not suppress an ordinary launch.
  state.remoteModePausedItem = typeof returning?.returnId === "string" && returning.returnId
    ? returning.pausedItem || null : null;
  state.remoteModeReturn = returning?.returnId ? returning : null;
  const restore = remoteModeReturnRestore(returning);
  if (restore) state.pendingPlaybackRestore = restore;
  mode.awaitingStartup = false;
  // A snapshot accepted while the return was unknown deferred its advance
  // countdown. Arm it once now unless this launch holds that song paused.
  const deferred = state.remoteModeDeferredTransition;
  state.remoteModeDeferredTransition = null;
  if (deferred && state.data) maybeShowSongTransitionOverlay(deferred.previousData, state.data);
}

async function finishRemoteModeReturn() {
  const returning = state.remoteModeReturn;
  if (!returning || !state.hasValidStateResponse || returning.finishing) return;
  returning.finishing = true;
  try {
    if (state.data.session_flags?.startup_choice_pending === true) {
      await apiPostStateSnapshot("/api/session/startup-choice", {choice:"continue"});
    }
    if (state.data.session_flags?.startup_choice_pending !== false) return;
    await window.BilikaraAndroidPlatform.remoteMode.completeReturn(returning.returnId);
    state.remoteModeReturn = null;
    render();
    if (returning.rescan) document.getElementById("android-remote-switch")?.click();
  } finally { returning.finishing = false; }
}

async function startPolling() {
  hydrateLocalPreferences();
  let preferencesFailed = false;
  state.updatePreferencesHydration = hydrateNativeUpdatePreferences().catch(() => {
    // An unreadable native choice must not turn a previously disabled check on.
    state.updateAutomaticEnabled = false;
    preferencesFailed = true;
  });
  const [, catalogReady] = await Promise.all([loadTranslations(), window.BilikaraCatalogCategories?.load(fetchHostApi).then(() => true, () => false)]);
  if (catalogReady === false) setAppMessage(t("gatcha.catalogUnavailable"), true);
  await state.updatePreferencesHydration;
  if (window.BilikaraAndroidPlatform?.remoteMode) {
    try { await readRemoteModeStartup(); } catch (error) { setAppMessage(error.message, true); }
  }
  if (preferencesFailed) setAppMessage(t("service.updatePreferencesFailed"), true);
  initializeHostShell();
  bindContributorSettings();
  syncApplicationRestartAvailability();
  initSearchDetailController();
  await initializeLocalPresentation();
  // Select the execution engine before the first program can be mounted.
  bindMediaEngineSettings();
  // A replaced document's native execution must be confirmed retired before
  // this document starts any playback. Unavailable engines confirm at once.
  const documentRetirement = nativePlaybackModule()?.confirmDocumentRetired?.();
  if (documentRetirement) {
    const retirement = documentRetirement.then(() => {
      if (state.nativeDocumentRetirement === retirement) state.nativeDocumentRetirement = null;
      return true;
    });
    state.nativeDocumentRetirement = retirement;
  }
  try { await hydrateMediaEngineStatus(); } catch { state.mediaEngineStatus = null; }
  try {
    await fetchState();
    if (state.remoteModeReturn) await finishRemoteModeReturn();
  } catch (error) {
    if (shouldReportStateFetchError(error)) {
      setAppMessage(error.message, true);
    }
  }
  if (!state.data?.session_flags?.startup_choice_pending) {
    try { await reportMediaCapabilities(); } catch {
      // Capability reporting must not block the Host UI; the Rust limits remain.
    }
  }
  await restartHostPlaybackAfterBootstrap();
  // The native backend/origin and initial page theme are both settled now.
  // Do this once at bootstrap, not on polling or progress snapshots.
  syncNativeWindowTheme();
  window.setInterval(()=>void pollHostState(),pollIntervalMs);
}

async function pollHostState({replace=false}={}) {
  // A stalled transfer can leave every polled revision identical.
  if (hasDownloadingItems(state.data)) refreshRetryButtons();
  if(state.statePollInFlight&&!replace)return;
  if(replace)state.statePollController?.abort();
  const controller=new AbortController(),lease=(state.statePollLease||0)+1;
  state.statePollLease=lease;state.statePollController=controller;state.statePollInFlight=true;
  try {
    if (window.BilikaraAndroidPlatform?.remoteMode?.awaitingStartup) {
      await readRemoteModeStartup();
      render();
    }
    await fetchState({signal:controller.signal});
    if (state.remoteModeReturn) {
      await finishRemoteModeReturn();
      if (!state.remoteModeReturn) await reportMediaCapabilities();
    }
    await restartHostPlaybackAfterBootstrap();
  }
  catch(error){if(lease===state.statePollLease&&error.name!=='AbortError'&&shouldReportStateFetchError(error))setAppMessage(error.message,true);}
  finally{if(lease===state.statePollLease){state.statePollInFlight=false;state.statePollController=null;}}
}

async function restartHostPlaybackAfterBootstrap() {
  if (state.remoteModeReturn || globalThis.BilikaraAndroidPlatform?.remoteMode?.awaitingStartup) return false;
  if (!state.hostPlaybackBootstrapRestartPending || !state.hasValidStateResponse || state.data?.session_flags?.startup_choice_pending) {
    return false;
  }
  state.hostPlaybackBootstrapRestartPending = false;
  if (!state.data?.playback_program) {
    return false;
  }
  try {
    const accepted = await apiPostStateSnapshot("/api/player/restart-program");
    if (accepted) {
      render();
    }
    return accepted;
  } catch (error) {
    setAppMessage(error.message, true);
    return false;
  }
}

async function restartHostPlaybackAfterPageRestore() {
  if (
    !state.pageHidePlaybackRestartRequired
    || state.pageRestoreRestartInFlight
  ) {
    return false;
  }
  if (!state.data?.playback_program) {
    state.pageHidePlaybackRestartRequired = false;
    state.pageHiddenPlaybackGeneration = null;
    return false;
  }
  const pageHiddenPlaybackGeneration = state.pageHiddenPlaybackGeneration;
  state.pageRestoreRestartInFlight = true;
  let accepted = false;
  try {
    accepted = await apiPostStateSnapshot("/api/player/restart-program");
  } catch (error) {
    setAppMessage(error.message, true);
  } finally {
    state.pageHidePlaybackRestartRequired = false;
    state.pageHiddenPlaybackGeneration = null;
    state.pageRestoreRestartInFlight = false;
  }
  const acceptedNewerProgramWhileRestartWasPending = Boolean(
    !accepted
    && Number.isSafeInteger(pageHiddenPlaybackGeneration)
    && Number.isSafeInteger(state.data?.playback_generation)
    && state.data.playback_generation > pageHiddenPlaybackGeneration
    && state.data?.playback_program
  );
  if (accepted || acceptedNewerProgramWhileRestartWasPending) {
    const session = state.hostPlaybackSession;
    if (
      session?.phase === "retired"
      && session.playbackGeneration === state.data.playback_generation
      && playbackProgramDescriptorsEqual(
        session.playbackProgram,
        state.data.playback_program,
      )
      && !session.video
      && !session.audio
    ) {
      state.hostPlaybackSession = null;
    }
    render();
  }
  return accepted;
}

window.visualViewport?.addEventListener?.("resize", scheduleConfirmPopoverPositionSync);
window.visualViewport?.addEventListener?.("scroll", scheduleConfirmPopoverPositionSync);
document.fonts?.addEventListener?.("loadingdone", scheduleConfirmPopoverPositionSync);
window.visualViewport?.addEventListener?.("resize", scheduleRowMenuGeometry);
window.visualViewport?.addEventListener?.("scroll", scheduleRowMenuGeometry);
document.fonts?.addEventListener?.("loadingdone", scheduleRowMenuGeometry);
window.addEventListener("resize", () => {
  scheduleRowMenuGeometry();
  scheduleConfirmPopoverPositionSync();
  renderHostWorkspaceSelection();
  schedulePersistentStageMeasurement();
  scheduleTopControlPopoverPositionSync();
  schedulePlaybackContextualTooltipPositionSync();
  syncAudioVariantOverflow();
});
window.addEventListener("scroll", () => {
  scheduleRowMenuGeometry();
  scheduleConfirmPopoverPositionSync();
  schedulePlaybackContextualTooltipPositionSync();
}, true);

window.addEventListener("pagehide", () => {
  const session = state.hostPlaybackSession;
  const restartRequired = Boolean(
    state.data?.playback_program
    && session?.video
    && session?.audio
    && isCurrentHostPlaybackSession(session, session.video, session.audio),
  );
  state.pageHidePlaybackRestartRequired = restartRequired;
  state.pageHiddenPlaybackGeneration = restartRequired
    ? session.playbackGeneration
    : null;
  teardownMountedPlayer();
  disposeSharedAudioContext();
  teardownLocalPresentationListeners();
  disconnectClient();
});
window.addEventListener("beforeunload", disconnectClient);
// The shell requests this before waiting for backend cleanup. Keep the UI
// thread free to unload the WebView media and stop Web Audio immediately.
window.addEventListener("bilikara-before-close", () => {
  state.desktopClosing = true;
  teardownMountedPlayer();
  disposeSharedAudioContext();
  disconnectClient();
});
window.addEventListener("pageshow", event => {
  if(event?.persisted&&state.hasValidStateResponse&&isWebKitPlaybackRuntime())void pollHostState({replace:true});
  initializeLocalPresentation().catch(() => {});
  renderVolumeControls(frontendPlaybackMode(state.data?.playback_mode));
  restartHostPlaybackAfterPageRestore().catch(() => {});
});

startPolling();

// Cancels the operation owned by the native desktop Host. A committed helper
// explicitly rejects cancellation; closing the UI never claims rollback.
document.getElementById("update-cancel-button")?.addEventListener("click", async (event) => {
  const button = event.currentTarget;
  if (button.disabled) return;
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  try {
    const result = await globalThis.BilikaraHostUpdates.cancel();
    if (state.data) state.data.app_update = result;
    renderUpdatePreviewControl();
    setAppMessage(result.message);
  } catch (error) { setAppMessage(error.message, true); }
  finally { button.disabled = false; button.removeAttribute("aria-busy"); }
});
