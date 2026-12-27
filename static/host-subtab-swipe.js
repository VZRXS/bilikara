// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Canonical Host adapters for the shared, section-local leaf resolver. */
(() => {
  "use strict";
  const api = window.BilikaraSubTabSwipe;
  if (!api || !elements.hostWorkspaceRegion) return;
  const modes = (buttons, key) => [...(buttons || [])].map(button => ({
    id: button.dataset[key], hidden: button.hidden || button.classList.contains('hidden') || button.getAttribute('aria-hidden') === 'true',
    disabled: button.disabled || button.getAttribute('aria-disabled') === 'true',
  }));
  function requestTree() {
    const children = {
      search: modes(elements.searchModeButtons, 'searchMode'),
      discover: modes(elements.discoverModeButtons, 'discoverMode'),
      sources: modes(elements.sourcesModeButtons, 'sourcesMode'),
    };
    const nodes = modes(elements.requestSubviewButtons, 'requestView').map(node =>
      children[node.id] ? {...node, children:children[node.id]} : node);
    const random = hostWorkspaceButton('random');
    if (random && !random.disabled) nodes.push({id:'random'});
    return [{id:'request',children:nodes}];
  }
  function scope() {
    if (window.BilikaraHostLayout?.isPortrait()) return window.BilikaraHostLayout.primarySection();
    return hostWorkspaceButton(state.activeHostWorkspace)?.dataset.compactPage || '';
  }
  function tree() {
    return scope() === 'request' ? requestTree() : scope() === 'queue'
      ? [{id:'queue',children:['queue','history'].map(id => ({id,disabled:hostWorkspaceButton(id)?.disabled !== false}))}]
      : [];
  }
  function current() {
    if (scope() === 'queue') return `queue.${state.activeHostWorkspace}`;
    if (scope() !== 'request') return '';
    if (state.activeHostWorkspace === 'random') return 'request.random';
    const view = state.requestSubview;
    const child = {search:state.searchMode, discover:state.discoverMode, sources:state.sourcesMode}[view];
    return `request.${view}${child ? `.${child}` : ''}`;
  }
  const panel = () => window.BilikaraHostLayout?.isPortrait() ? elements.hostWorkspaceRegion : content();
  function content() {
    if (state.activeHostWorkspace === 'request') {
      const view = state.requestSubview, child = {search:state.searchMode,discover:state.discoverMode,sources:state.sourcesMode}[view];
      return elements.requestWorkspace?.querySelector(child ? `[data-${view === 'sources' ? 'sources' : view}-panel="${child}"]` : `[data-request-panel="${view}"]`);
    }
    return [...elements.hostWorkspacePanels].find(node => node.dataset.hostWorkspacePanel === state.activeHostWorkspace);
  }
  function commit(path) {
    if (path[0] !== scope() || !api.flatten(tree()).some(leaf => leaf.key === path.join('.'))) return false;
    if (path[0] === 'queue') activateHostWorkspace(path[1], {inputOrigin:'host-navigation'});
    else if (path[1] === 'random') activateHostWorkspace('random', {inputOrigin:'host-navigation'});
    else {
      if (state.activeHostWorkspace === 'request') rememberRequestScrollPosition();
      const view = path[1], child = path[2];
      if (view === 'search') {state.searchMode = child;state.focusedSearchMode = child;}
      if (view === 'discover') {state.discoverMode = child;state.focusedDiscoverMode = child;state.catalogAdvancedTool = '';}
      if (view === 'sources') {state.sourcesMode = child;state.focusedSourcesMode = child;}
      if (state.activeHostWorkspace !== 'request') {
        state.requestSubview = view;state.focusedRequestSubview = view;
        activateHostWorkspace('request', {inputOrigin:'host-navigation'});
      }
      activateRequestSubview(view, {rememberScroll:false});
    }
    window.BilikaraHostLayout?.rememberSubTabs?.();
    return true;
  }
  function restore(route) {
    if (!route || typeof route !== 'object') return;
    state.requestSubview = normalizeRequestSubview(route.view);
    state.searchMode = normalizeSearchMode(route.search);
    state.discoverMode = normalizeDiscoverMode(route.discover);
    state.sourcesMode = normalizeSourcesMode(route.sources);
    state.focusedRequestSubview = state.requestSubview;
    state.focusedSearchMode = state.searchMode;state.focusedDiscoverMode = state.discoverMode;state.focusedSourcesMode = state.sourcesMode;
    state.catalogAdvancedTool = '';
    if (state.activeHostWorkspace === 'request') syncRequestSubviewSelection();
  }
  // Navigation owns its complete hit area. Resource headings/counts and
  // unoccupied space inside the active panel follow its leaf route.
  const fixedZones = () => [...document.querySelectorAll(
    '#android-page-tools,.request-workspace-navigation,.request-mode-head,.host-peer-head,.queue-card-head,[role="tablist"]')];
  // From a row of its own to another one: that of the next view, or the common
  // one, where the block still stands at the view that is left.
  function levels(from, to) {
    const deeper = Boolean(to[2]);
    return {
      leave: button('#android-request-tabs > .request-mode-head'),
      come: button(deeper ? `[data-request-panel="${to[1]}"] > .request-mode-head` : '#android-request-tabs > .request-subview-tabs'),
      tabs(twin) {
        if (!deeper) return [from, to].map(path => twin.querySelector(path[1] === 'random' ? '#android-request-random' : `[data-request-view="${path[1]}"]`));
        for (const tab of twin.querySelectorAll('[role="tab"]')) tab.setAttribute('aria-selected', String(tab.dataset[`${to[1]}Mode`] === to[2]));
        const tab = twin.querySelector('[aria-selected="true"]');
        return [tab, tab];
      },
    };
  }
  // The two pages of a swipe. A phone moves whole workspaces from edge to edge of
  // the screen; beside the rail only the content below the common tabs moves.
  const button = selector => document.querySelector(selector);
  function stage(from, to) {
    const portrait = Boolean(window.BilikaraHostLayout?.isPortrait());
    const workspace = path => path[0] === 'queue' || path[1] === 'random' ? path[1] : 'request';
    const fragment = name => [...elements.hostWorkspacePanels].find(node => node.dataset.hostWorkspacePanel === name);
    const inside = selector => elements.requestWorkspace?.querySelector(selector);
    const here = workspace(from), there = workspace(to), sameView = here === 'request' && from[1] === to[1];
    const shows = node => {
      const {requestPanel} = node.dataset;
      // On a phone the row of a view stands above all pages, not in one of them.
      if (portrait && node.classList.contains('request-mode-head')) return false;
      if (requestPanel) return there === 'request' ? requestPanel === to[1] : null;
      for (const view of ['search', 'discover', 'sources']) {
        const mode = node.dataset[`${view}Panel`];
        if (mode && view === to[1]) return mode === to[2];
      }
      return null;
    };
    const tabs = from[0] === 'queue' ? [from, to].map(path => portrait ? button(`[data-android-workspace="${path[1]}"]`) : hostWorkspaceButton(path[1]))
      : sameView ? [from, to].map(path => button(`[data-${path[1]}-mode="${path[2]}"]`))
      : here !== there && !portrait ? [here, there].map(hostWorkspaceButton)
      : [from, to].map(path => button(path[1] === 'random' ? '#android-request-random' : `[data-request-view="${path[1]}"]`));
    if (portrait || here !== there) return {from: fragment(here), to: fragment(there), parent: elements.hostWorkspaceRegion, stride: portrait ? innerWidth : 0, shows, tabs,
      levels: portrait && from[0] === 'request' && from[2] && !sameView ? levels(from, to) : null,
      open() {
        if (!portrait) return null;
        document.documentElement.dataset.hostSubtabMotion = 'true';
        return () => { delete document.documentElement.dataset.hostSubtabMotion; };
      }};
    const page = path => sameView ? inside(`[data-${path[1]}-panel="${path[2]}"]`) : inside(`[data-request-panel="${path[1]}"]`);
    return {from: page(from), to: page(to), shows, tabs};
  }
  const binding = api.bind(elements.appShell,{scope,tree,current,commit,panel,content,stage,fixedZones,
    allowed:() => ['queue','request'].includes(scope()) && !state.catalogAdvancedTool
      && ![...sourceRemovalEditors.values()].some(editor => editor.interacting || editor.editing || editor.pending)});
  // A picture may show the search page before anybody opened it: with its icons.
  for (const form of [elements.searchForm, elements.sharedSearchForm]) window.BilikaraBrowseSearch?.primary(form, {translate: t});
  window.BilikaraHostSubTabs = {tree,current,restore,cancel:binding.cancel};
})();
