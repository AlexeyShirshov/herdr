// installed by herdr
// managed by herdr; reinstalling or updating the integration overwrites this file.
// HERDR_INTEGRATION_ID=opencode-tui
// HERDR_INTEGRATION_VERSION=14

import net from "node:net";

const SOURCE = "herdr:opencode";
const AGENT = "opencode";
const ROUTE_POLL_INTERVAL_MS = 100;
const SELECTION_RETRY_DELAYS_MS = [100, 400, 1_000];

function requestOnce(sessionID, state, seq, isCurrent = () => true) {
  const paneId = process.env.HERDR_PANE_ID;
  if (!paneId) {
    return Promise.resolve(true);
  }
  return requestWithParams(
    state === undefined ? "pane.report_agent_session" : "pane.report_agent",
    {
      pane_id: paneId,
      source: SOURCE,
      agent: AGENT,
      agent_session_id: sessionID,
      ...(state === undefined ? { session_start_source: "select" } : { state, seq }),
    },
    isCurrent,
  );
}

function makeInstanceId() {
  return `oc-${process.pid}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

function requestWithParams(method, params, isCurrent = () => true) {
  const socketPath = process.env.HERDR_SOCKET_PATH;
  if (!socketPath) {
    return Promise.resolve(true);
  }

  const socketEndpoint =
    process.platform === "win32" ? `\\\\.\\pipe\\${socketPath}` : socketPath;
  const request = {
    id: `${SOURCE}:tui:${Date.now()}:${Math.floor(Math.random() * 1_000_000)
      .toString()
      .padStart(6, "0")}`,
    method,
    params,
  };

  return new Promise((resolve) => {
    let settled = false;
    let timer;
    const settle = (delivered) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      client.destroy();
      resolve(delivered);
    };
    const client = net.createConnection(socketEndpoint, () => {
      if (!isCurrent()) {
        settle(false);
        return;
      }
      client.write(`${JSON.stringify(request)}\n`);
    });

    // A plain timer, not socket.setTimeout, so a connection that never finishes
    // connecting still settles and cannot block later reports behind the queue.
    timer = setTimeout(() => settle(false), 500);
    timer.unref?.();
    client.on("data", () => settle(true));
    client.on("error", () => settle(false));
    client.on("end", () => settle(false));
    client.on("close", () => settle(false));
  });
}

export default {
  id: "herdr.opencode.session-selection",
  // Keep this plain object dependency-free: V1 and V2 expose different SDK
  // packages, but both loaders accept their own lifecycle entry on this object.
  setup,
  tui,
};

async function tui(api) {
  if (process.env.HERDR_ENV !== "1" || !process.env.HERDR_SOCKET_PATH || !process.env.HERDR_PANE_ID) return;

  let disposed = false;
  let context;
  let sequence = Date.now() * 1000;
  let chain = Promise.resolve();

  function routeID() {
    const route = api.route.current;
    return route?.name === "session" ? route.params?.sessionID : undefined;
  }

  function current(ctx) {
    return !disposed && context === ctx && routeID() === ctx.route;
  }

  async function read(ctx, request) {
    const result = await request({
      signal: AbortSignal.any([ctx.controller.signal, AbortSignal.timeout(5_000)]),
      throwOnError: true,
    });
    if (!current(ctx) || result?.data === undefined) throw new Error("session data unavailable");
    return result.data;
  }

  // The first selected session owns this pane's subtree. Browsing descendants
  // keeps that boundary; directly attaching to a child does not claim siblings.
  function root(ctx, id) {
    const seen = new Set();
    while (typeof id === "string" && !seen.has(id) && !ctx.deleted.has(id)) {
      seen.add(id);
      if (id === ctx.boundary) return id;
      const session = ctx.sessions.get(id) ?? api.state.session.get(id);
      if (!session) return;
      if (!session.parentID) return id;
      id = session.parentID;
    }
  }

  async function resolveRoot(ctx, id) {
    const seen = new Set();
    while (typeof id === "string" && !seen.has(id) && !ctx.deleted.has(id)) {
      seen.add(id);
      if (id === ctx.boundary) return id;
      let session = ctx.sessions.get(id) ?? api.state.session.get(id);
      if (!session) {
        if (!ctx.lookups.has(id)) {
          const requestedID = id;
          const lookup = read(ctx, (options) => api.client.session.get({ sessionID: requestedID }, options));
          ctx.lookups.set(id, lookup);
          lookup.finally(() => ctx.lookups.delete(requestedID)).catch(() => {});
        }
        session = await ctx.lookups.get(id);
        if (ctx.deleted.has(id)) return;
        session = ctx.sessions.get(id) ?? session;
        if (session.id !== id) throw new Error("unexpected session identity");
        ctx.sessions.set(id, session);
      }
      if (!session.parentID) return id;
      id = session.parentID;
    }
  }

  function owners(ctx) {
    return new Set([...ctx.statuses.keys(), ...[...ctx.blockers.values()].map((r) => r.sessionID)]);
  }

  function state(ctx) {
    if (ctx.settled) return "idle";
    for (const request of ctx.blockers.values()) {
      if (root(ctx, request.sessionID) === ctx.selected) return "blocked";
    }
    if (ctx.errors.has(ctx.selected)) return "blocked";
    for (const id of ctx.statuses.keys()) {
      if (root(ctx, id) === ctx.selected) return "working";
    }
    if (ctx.hydrated && [...owners(ctx)].every((id) => root(ctx, id) !== undefined)) return "idle";
  }

  function publish(ctx, selection = false) {
    if (!current(ctx) || !ctx.selected) return;
    ctx.selectionPending ||= selection;
    if (ctx.queued) return;
    ctx.queued = true;
    chain = chain.then(async () => {
      ctx.queued = false;
      const selected = ctx.selected;
      const isCurrent = () => current(ctx) && !!selected && ctx.selected === selected &&
        (ctx.settled || root(ctx, ctx.route) === selected);
      if (!isCurrent()) return;
      if (ctx.selectionPending) {
        if (!await requestOnce(selected, undefined, undefined, isCurrent)) {
          ctx.retryAt = Date.now() + 500;
          return;
        }
        if (!isCurrent()) return;
        ctx.selectionPending = false;
        ctx.lastState = undefined;
      }
      const value = state(ctx);
      if (value === undefined || value === ctx.lastState) return;
      const delivered = await requestOnce(selected, value, ++sequence, isCurrent);
      if (!isCurrent()) return;
      ctx.lastState = delivered ? value : undefined;
      if (!delivered) ctx.retryAt = Date.now() + 500;
    }).catch(() => {
      if (current(ctx)) {
        ctx.lastState = undefined;
        ctx.retryAt = Date.now() + 500;
      }
    });
  }

  function retire(ctx, route) {
    ctx?.controller?.abort();
    context = ctx?.selected
      ? { route, selected: ctx.selected, settled: true, retryAt: Infinity }
      : undefined;
    if (context) publish(context);
  }

  function reconcile(ctx) {
    if (!current(ctx)) return;
    publish(ctx);
    if (ctx.resolving) {
      ctx.resolveAgain = true;
      return;
    }
    ctx.resolving = true;
    void (async () => {
      const ancestor = await resolveRoot(ctx, ctx.route);
      if (!current(ctx) || !ancestor) return;
      const selected = ancestor === ctx.boundary ? ctx.boundary : ctx.route;
      if (selected !== ctx.selected) {
        ctx.boundary = selected;
        ctx.selected = selected;
        publish(ctx, true);
      }
      // Fetch ancestry only for active/request-bearing sessions, not historical trees.
      await Promise.all([...owners(ctx)].map((id) => resolveRoot(ctx, id)));
      if (current(ctx)) publish(ctx);
    })().catch(() => {
      if (current(ctx)) ctx.retryAt = Date.now() + 500;
    }).finally(() => {
      ctx.resolving = false;
      if (ctx.resolveAgain) {
        ctx.resolveAgain = false;
        reconcile(ctx);
      }
    });
  }

  function clearRequests(ctx, matches) {
    for (const [key, request] of ctx.blockers) if (matches(request)) ctx.blockers.delete(key);
  }

  function terminalTool(part) {
    return part?.type === "tool" && ["completed", "error"].includes(part.state?.status);
  }

  function apply(ctx, event) {
    const data = event.properties;
    if (!data) return;
    if (event.type === "message.part.updated") {
      const part = data.part;
      if (terminalTool(part)) {
        clearRequests(ctx, (r) => r.sessionID === part.sessionID &&
          r.tool?.messageID === part.messageID && r.tool?.callID === part.callID);
      }
      return;
    }
    const id = data.sessionID ?? data.info?.id;
    if (typeof id !== "string" || ctx.deleted.has(id)) return;
    switch (event.type) {
      case "session.created":
      case "session.updated":
        if (data.info) ctx.sessions.set(id, data.info);
        break;
      case "session.deleted":
        ctx.deleted.add(id);
        ctx.sessions.delete(id);
        ctx.statuses.delete(id);
        ctx.errors.delete(id);
        clearRequests(ctx, (r) => r.sessionID === id);
        if (ctx.selected === id) retire(ctx, ctx.route);
        break;
      case "session.status":
      case "session.idle": {
        const status = event.type === "session.idle" ? "idle" : data.status?.type;
        if (status === "busy" || status === "retry") {
          ctx.statuses.set(id, status);
          ctx.errors.delete(id);
        } else if (status === "idle") {
          ctx.statuses.delete(id);
          ctx.errors.delete(id);
        }
        break;
      }
      case "session.error":
        if (data.error?.name !== "MessageAbortedError") ctx.errors.add(id);
        break;
      case "permission.asked":
      case "question.asked":
        if (typeof data.id === "string") ctx.blockers.set(`${event.type.split(".")[0]}:${data.id}`, data);
        break;
      case "permission.replied":
      case "question.replied":
      case "question.rejected":
        ctx.blockers.delete(`${event.type.split(".")[0]}:${data.requestID}`);
        break;
    }
  }

  async function hydrate(ctx) {
    if (!current(ctx) || ctx.loading) return;
    ctx.loading = true;
    try {
      const [statuses, permissions, questions] = await Promise.all([
        read(ctx, (options) => api.client.session.status(undefined, options)),
        read(ctx, (options) => api.client.permission.list(undefined, options)),
        read(ctx, (options) => api.client.question.list(undefined, options)),
      ]);
      if (!statuses || typeof statuses !== "object" || Array.isArray(statuses) ||
          !Object.values(statuses).every((s) => ["busy", "retry", "idle"].includes(s?.type)) ||
          !Array.isArray(permissions) || !Array.isArray(questions)) {
        throw new Error("incomplete session snapshot");
      }
      const messages = new Map();
      const blockers = new Map();
      let validated = true;
      await Promise.all([["permission", permissions], ["question", questions]].flatMap(([kind, requests]) =>
        requests.map(async (request) => {
          if (ctx.deleted.has(request.sessionID)) return;
          if (request.tool) {
            const { messageID, callID } = request.tool;
            const key = `${request.sessionID}:${messageID}`;
            if (!messages.has(key)) messages.set(key, read(ctx, (options) => api.client.session.message({
              sessionID: request.sessionID, messageID,
            }, options)));
            try {
              const message = await messages.get(key);
              const part = message.parts?.find((p) => p.type === "tool" && p.callID === callID);
              // OpenCode can retain pending requests after abort. Status alone is
              // insufficient: the same session may already be running a new turn.
              if (terminalTool(part)) return;
            } catch {
              validated = false;
            }
          }
          if (!ctx.deleted.has(request.sessionID)) blockers.set(`${kind}:${request.id}`, request);
        })));
      if (!current(ctx)) return;
      ctx.statuses = new Map(Object.entries(statuses)
        .filter(([id, status]) => !ctx.deleted.has(id) && (status.type === "busy" || status.type === "retry")));
      ctx.blockers = blockers;
      // Preserve deltas until hydration succeeds, including retry backoff:
      // a later snapshot must not revive a replied or cancelled request.
      for (const event of ctx.events) apply(ctx, event);
      ctx.hydrated = validated;
      if (!validated) ctx.retryAt = Date.now() + 500;
      reconcile(ctx);
    } catch {
      if (current(ctx)) ctx.retryAt = Date.now() + 500;
    } finally {
      ctx.loading = false;
      if (ctx.hydrated) ctx.events = [];
    }
  }

  function syncSelection(reset = false) {
    if (disposed) return;
    const id = routeID();
    if (reset || id !== context?.route) {
      if (typeof id !== "string" || !id) {
        retire(context, id);
        return;
      }
      const boundary = context?.settled ? undefined : context?.selected;
      context?.controller?.abort();
      const ctx = {
        route: id, boundary, controller: new AbortController(), sessions: new Map(), lookups: new Map(),
        statuses: new Map(), blockers: new Map(), errors: new Set(), deleted: new Set(),
        events: [], hydrated: false, loading: false, resolving: false,
        retryAt: Infinity, selectionAt: 0, retryIndex: 0,
      };
      context = ctx;
      reconcile(ctx);
      void hydrate(ctx);
    }
    const ctx = context;
    if (!ctx) return;
    if (!ctx.settled && ctx.selected && Date.now() >= ctx.selectionAt) {
      publish(ctx, true);
      const delay = SELECTION_RETRY_DELAYS_MS[ctx.retryIndex++];
      ctx.selectionAt = delay === undefined ? Infinity : Date.now() + delay;
    }
    if (Date.now() >= ctx.retryAt) {
      ctx.retryAt = Infinity;
      if (ctx.settled) publish(ctx);
      else {
        if (!ctx.hydrated) void hydrate(ctx);
        reconcile(ctx);
      }
    }
  }

  const subscriptions = [
    "session.created", "session.updated", "session.deleted", "session.status", "session.idle", "session.error",
    "permission.asked", "permission.replied", "question.asked", "question.replied", "question.rejected",
    "message.part.updated",
  ].map((type) => api.event.on(type, (event) => {
    if (type === "message.part.updated" && !terminalTool(event.properties?.part)) return;
    syncSelection();
    const ctx = context;
    if (!ctx || ctx.settled) return;
    if (ctx.loading || !ctx.hydrated) ctx.events.push(event);
    apply(ctx, event);
    reconcile(ctx);
  }));
  for (const type of ["server.connected", "server.instance.disposed", "global.disposed"]) {
    subscriptions.push(api.event.on(type, () => syncSelection(true)));
  }
  const poll = setInterval(syncSelection, ROUTE_POLL_INTERVAL_MS);
  api.lifecycle.onDispose(() => {
    // The integration session is ending: release the pane's agent authority
    // so the Agents row (and its tokens) leave with this TUI instead of
    // lingering until the process probe notices the shell alone again.
    const paneId = process.env.HERDR_PANE_ID;
    if (paneId) {
      void requestWithParams("pane.clear_agent_authority", {
        pane_id: paneId,
        source: SOURCE,
        seq: ++sequence,
      }, () => true);
    }
    disposed = true;
    context?.controller?.abort();
    clearInterval(poll);
    for (const unsubscribe of subscriptions) unsubscribe();
  });
  syncSelection();
}

function setup(api) {
  if (process.env.HERDR_ENV !== "1" || !process.env.HERDR_SOCKET_PATH || !process.env.HERDR_PANE_ID) return;

  let disposed = false;
  let selected;
  let generation = 0;
  let sequence = Date.now() * 1000;
  let chain = Promise.resolve();
  let retryIndex = 0;
  let nextSelectionAt = 0;
  let state = "idle";
  let retryTimer;
  const sessions = new Map();
  let blockers = new Map();
  // Event callbacks may precede cache updates. Retain each delta until the
  // cache reflects it, so late hydration cannot undo a reply or lose an ask.
  const blockerChanges = new Map();

  // OpenCode root-tab reporting over the Herdr socket. The instance id is
  // fresh per setup; the binding id comes from the subscription ack and
  // changes on every reconnect. Reports use short connections (like the
  // agent reports above); the subscription stream only delivers requests.
  const tabInstanceId = makeInstanceId();
  let tabBindingId;
  let tabSocket;
  let tabSeq = 0;
  let tabLastSignature = "";
  let tabChain = Promise.resolve();
  let tabReconnectTimer;
  let tabStopped = false;
  let tabUnavailable = false;
  let tabConnectFailures = 0;

  function root(id) {
    const seen = new Set();
    while (typeof id === "string" && !seen.has(id)) {
      seen.add(id);
      const session = api.data.session.get(id) ?? sessions.get(id);
      if (!session) return;
      if (!session.parentID) return id;
      id = session.parentID;
    }
  }

  function current() {
    const route = api.ui.router.current();
    return route.type === "session" ? root(route.sessionID) : undefined;
  }

  // Descendant sessions can outlive the root turn (detached/background
  // subagents) and may be missing from family(); the sessions seen via
  // session.created events carry parentID links, so union both sources.
  function descendantIDs(sessionID) {
    const parentOf = (id) => {
      try {
        return sessions.get(id)?.parentID ?? api.data.session.get?.(id)?.parentID;
      } catch {
        return undefined;
      }
    };
    const out = [];
    for (const id of sessions.keys()) {
      if (id === sessionID) continue;
      let current = id;
      const seen = new Set();
      while (typeof current === "string" && !seen.has(current)) {
        seen.add(current);
        const parent = parentOf(current);
        if (parent === sessionID) {
          out.push(id);
          break;
        }
        if (!parent) break;
        current = parent;
      }
    }
    return out;
  }

  // The data cache reports a busy session as the string "running" in
  // some builds and as a status object ({type:"busy"|"retry"}) in
  // others; accept every busy shape.
  function sessionBusy(sessionID) {
    try {
      const status = api.data.session.status?.(sessionID);
      return status === "running" || status === "busy" ||
        status?.type === "running" || status?.type === "busy" || status?.type === "retry";
    } catch {
      return false;
    }
  }

  // A root session waiting on a subagent looks idle itself while a
  // descendant runs. Poll family/descendant statuses on the existing
  // refresh ticks instead of subscribing per descendant.
  function familyBusy(sessionID) {
    let members = [sessionID];
    try {
      const family = api.data.session.family?.(sessionID);
      if (Array.isArray(family) && family.length) members = family;
    } catch {}
    const all = new Set([sessionID, ...members, ...descendantIDs(sessionID)]);
    for (const member of all) {
      if (sessionBusy(member)) return true;
    }
    return familyHasRunningJob(all);
  }

  // The native footer counts a subagent active while it owns running jobs
  // even when every descendant session itself reports idle (an idle
  // intermediate session waiting on a nested subagent, or a subagent
  // session that ended its turn while a background shell job it launched
  // is still running). api.data.job.list is keyed by the owning session
  // in the tree and the job kind varies (subagent, shell, ...), so any
  // running job owned by any family member means still working.
  function familyHasRunningJob(members) {
    for (const member of members) {
      let jobs;
      try {
        jobs = api.data.job?.list?.(member);
      } catch {
        continue;
      }
      if (!Array.isArray(jobs)) continue;
      if (jobs.some((job) => job?.status === undefined || job?.status === "running")) {
        return true;
      }
    }
    return false;
  }

  function selectedState() {
    if (blockers.size || state === "blocked") return "blocked";
    if (state === "working" || (selected && familyBusy(selected))) return "working";
    return "idle";
  }

  // Selection and lifecycle use one queue. Recheck attribution at dispatch,
  // not just when receiving the event, and reject A -> B -> A stale work too.
  function enqueue(value) {
    const sessionID = selected;
    const revision = generation;
    const isCurrent = () => !disposed && revision === generation && !!sessionID && current() === sessionID;
    chain = chain.then(async () => {
      if (!isCurrent()) return;
      const delivered = await requestOnce(sessionID, value, value === undefined ? undefined : ++sequence, isCurrent);
      if (!delivered) scheduleStateRetry();
    }).catch(() => {});
  }

  // A dropped report must not strand the pane on a stale state once the
  // selection retry schedule has run out: resend the latest state until the
  // socket accepts it or the selection is no longer current.
  function scheduleStateRetry() {
    if (disposed || retryTimer) return;
    retryTimer = setTimeout(() => {
      retryTimer = undefined;
      publish();
    }, 500);
    retryTimer.unref?.();
  }

  function publish() {
    enqueue(selectedState());
  }

  function changeBlocker(id, kind, requestID, present) {
    if (typeof requestID !== "string") return;
    const key = `${kind}:${requestID}`;
    blockerChanges.set(key, { id, kind, present });
    if (present) blockers.set(key, id);
    else blockers.delete(key);
  }

  function reconcileBlockers() {
    const next = new Map();
    const hydrated = new Set();
    const members = new Set([selected, ...api.data.session.family(selected), ...blockers.values()]);
    for (const member of members) {
      if (root(member) !== selected) continue;
      for (const kind of ["permission", "form"]) {
        const items = api.data.session[kind].list(member);
        if (items === undefined) {
          for (const [key, owner] of blockers) {
            if (owner === member && key.startsWith(`${kind}:`)) next.set(key, owner);
          }
          continue;
        }
        hydrated.add(`${kind}:${member}`);
        for (const item of items) next.set(`${kind}:${item.id}`, member);
      }
    }
    for (const [key, change] of blockerChanges) {
      if (hydrated.has(`${change.kind}:${change.id}`) && next.has(key) === change.present) {
        blockerChanges.delete(key);
      } else if (change.present) {
        next.set(key, change.id);
      } else {
        next.delete(key);
      }
    }
    const changed = (blockers.size > 0) !== (next.size > 0);
    blockers = next;
    return changed;
  }

  function tabsApi() {
    try {
      return api.ui?.tabs;
    } catch {
      return undefined;
    }
  }

  // Open root tabs in OpenCode order (never project history or sub-agents).
  // With tabs disabled/unavailable this is the single selected root session.
  function rootTabEntries() {
    const tabs = tabsApi();
    let list;
    if (tabs && typeof tabs.list === "function") {
      try {
        const enabled = typeof tabs.enabled === "function" ? tabs.enabled() : true;
        if (enabled) list = tabs.list();
      } catch {
        list = undefined;
      }
    }
    if (!Array.isArray(list)) {
      if (!selected) return [];
      const id = root(selected) ?? selected;
      return [{ sessionID: id, active: true, busy: state === "working" }];
    }
    const out = [];
    const seen = new Set();
    for (const entry of list) {
      const rawID = entry?.sessionID ?? entry?.session_id ?? entry?.id;
      if (typeof rawID !== "string" || !rawID) continue;
      const id = root(rawID) ?? rawID;
      if (seen.has(id)) continue;
      seen.add(id);
      out.push({
        sessionID: id,
        active: entry?.active === true,
        busy: typeof entry?.busy === "boolean" ? entry.busy : undefined,
        unread: typeof entry?.unread === "string" ? entry.unread : undefined,
      });
    }
    return out;
  }

  // true: a permission/form is pending for this root; false: known none;
  // undefined: no data, so the tab state stays unknown.
  function tabPending(sessionID) {
    let known = false;
    let pending = false;
    let members = [sessionID];
    try {
      const family = api.data.session.family?.(sessionID);
      if (Array.isArray(family) && family.length) members = family;
    } catch {}
    for (const member of members) {
      for (const kind of ["permission", "form"]) {
        let items;
        try {
          items = api.data.session[kind]?.list?.(member);
        } catch {
          items = undefined;
        }
        if (items === undefined) continue;
        known = true;
        if (Array.isArray(items) && items.length) pending = true;
      }
    }
    for (const owner of blockers.values()) {
      if (root(owner) === sessionID) {
        known = true;
        pending = true;
      }
    }
    return known ? pending : undefined;
  }

  function tabStateFor(sessionID, busyFlag, unread) {
    if (tabPending(sessionID) === true) return "blocked";
    let session;
    try {
      session = api.data.session.get?.(sessionID) ?? sessions.get(sessionID);
    } catch {
      session = sessions.get(sessionID);
    }
    if (session?.outcome === "failed") return "blocked";
    let status;
    try {
      status = api.data.session.status?.(sessionID);
    } catch {
      status = undefined;
    }
    if (busyFlag === true || sessionBusy(sessionID) || familyBusy(sessionID) ||
        (sessionID === selected && state === "working")) {
      return "working";
    }
    // Unread completion on a tab that is not selected (the native tab bar
    // clears it on view): "activity" finished ok, "error" finished failed.
    if (unread === "error") return "blocked";
    if (unread === "activity") return "done";
    if (busyFlag === false || typeof status === "string" ||
        tabPending(sessionID) === false) {
      return "idle";
    }
    return "unknown";
  }

  function tabTitleFor(sessionID) {
    try {
      const title = api.data.session.get?.(sessionID)?.title ??
        sessions.get(sessionID)?.title;
      if (typeof title === "string") return title;
    } catch {}
    return "";
  }

  function currentTabsSnapshot(result) {
    const entries = rootTabEntries();
    const tabs = entries.map((entry) => ({
      session_id: entry.sessionID,
      title: tabTitleFor(entry.sessionID),
      state: tabStateFor(entry.sessionID, entry.busy, entry.unread),
    }));
    let active = entries.find((entry) => entry.active)?.sessionID ?? null;
    if (active === null && selected) {
      const selectedRoot = root(selected) ?? selected;
      if (tabs.some((tab) => tab.session_id === selectedRoot)) active = selectedRoot;
    }
    if (active !== null && !tabs.some((tab) => tab.session_id === active)) {
      active = null;
    }
    return {
      active_session_id: active,
      tabs,
      ...(result ? { result } : {}),
    };
  }

  function sendTabsReport(result) {
    const paneId = process.env.HERDR_PANE_ID;
    if (!paneId || !tabBindingId || tabStopped) return Promise.resolve(true);
    const snapshot = currentTabsSnapshot(result);
    const signature = JSON.stringify(snapshot);
    if (!result && signature === tabLastSignature) return Promise.resolve(true);
    tabLastSignature = signature;
    const bindingId = tabBindingId;
    const delivered = requestWithParams("pane.report_agent_tabs", {
      pane_id: paneId,
      source: SOURCE,
      agent: AGENT,
      instance_id: tabInstanceId,
      binding_id: bindingId,
      seq: ++tabSeq,
      active_session_id: snapshot.active_session_id,
      tabs: snapshot.tabs,
      ...(result ? { result } : {}),
    }, () => !tabStopped && tabBindingId === bindingId);
    return delivered.then((ok) => {
      if (!ok && tabLastSignature === signature) tabLastSignature = "";
      return ok;
    });
  }

  function syncTabs() {
    if (tabStopped || tabUnavailable || !tabBindingId) return;
    tabChain = tabChain.then(() => sendTabsReport(undefined)).catch(() => {});
  }

  function enqueueTabFocus(event) {
    tabChain = tabChain.then(async () => {
      if (tabStopped) return;
      const sessionID = event.session_id;
      const requestID = event.request_id;
      let outcome = "failed";
      try {
        if (rootTabEntries().some((entry) => entry.sessionID === sessionID)) {
          const tabs = tabsApi();
          const ok = typeof tabs?.focus === "function"
            ? tabs.focus(sessionID) === true
            : currentTabsSnapshot().active_session_id === sessionID;
          if (ok) {
            for (let attempt = 0; attempt < 10; attempt++) {
              if (currentTabsSnapshot().active_session_id === sessionID) {
                outcome = "focused";
                break;
              }
              await new Promise((resolve) => setTimeout(resolve, 50));
              if (tabStopped) return;
            }
          }
        }
      } catch {
        outcome = "failed";
      }
      const result = { request_id: requestID, outcome };
      // A result report is fire-once by contract with the client (its focus
      // deadline expires into "OpenCode tab unavailable"), so a socket
      // timeout under load must not abandon it: resend once with a fresh
      // seq. The server keeps the first result if this one races it.
      if (!await sendTabsReport(result) && !tabStopped) {
        await sendTabsReport(result);
      }
    }).catch(() => {});
  }

  function scheduleTabReconnect() {
    if (tabStopped || tabUnavailable || tabReconnectTimer) return;
    tabConnectFailures += 1;
    if (tabConnectFailures > 5) {
      // A server without tab support fails every attempt; fall back to the
      // stock integration silently instead of retrying forever.
      tabUnavailable = true;
      return;
    }
    tabReconnectTimer = setTimeout(() => {
      tabReconnectTimer = undefined;
      connectTabSocket();
    }, 500);
    tabReconnectTimer.unref?.();
  }

  function handleTabSocketMessage(message) {
    if (tabStopped) return;
    const bindings = message?.result?.agent_tab_bindings;
    if (Array.isArray(bindings)) {
      const mine = bindings.find((binding) =>
        binding?.pane_id === process.env.HERDR_PANE_ID &&
        typeof binding.binding_id === "string");
      if (mine) {
        tabBindingId = mine.binding_id;
        tabConnectFailures = 0;
        tabLastSignature = "";
        syncTabs();
      }
      return;
    }
    if (message?.error) {
      tabUnavailable = true;
      tabBindingId = undefined;
      tabSocket?.destroy();
      tabSocket = undefined;
      return;
    }
    const data = message?.data;
    const focused =
      (message?.event === "pane.agent_tab_focus_requested" && data) ||
      (data?.type === "pane_agent_tab_focus_requested" && data);
    if (focused &&
        data.pane_id === process.env.HERDR_PANE_ID &&
        data.instance_id === tabInstanceId &&
        data.binding_id === tabBindingId) {
      enqueueTabFocus(data);
    }
  }

  function connectTabSocket() {
    if (tabStopped || tabUnavailable || tabSocket) return;
    const paneId = process.env.HERDR_PANE_ID;
    const socketPath = process.env.HERDR_SOCKET_PATH;
    if (!paneId || !socketPath) return;
    const endpoint =
      process.platform === "win32" ? `\\\\.\\pipe\\${socketPath}` : socketPath;
    let client;
    try {
      client = net.createConnection(endpoint, () => {
        if (tabStopped) {
          client.destroy();
          return;
        }
        tabSocket = client;
        client.write(`${JSON.stringify({
          id: `${SOURCE}:tabs-subscribe`,
          method: "events.subscribe",
          params: {
            subscriptions: [{
              type: "pane.agent_tab_focus_requested",
              pane_id: paneId,
              instance_id: tabInstanceId,
            }],
          },
        })}\n`);
      });
    } catch {
      scheduleTabReconnect();
      return;
    }
    let buffer = "";
    client.on("data", (chunk) => {
      const text = chunk?.toString?.() ?? "";
      if (!text) return;
      buffer += text;
      let newline = buffer.indexOf("\n");
      while (newline >= 0) {
        const line = buffer.slice(0, newline);
        buffer = buffer.slice(newline + 1);
        if (line.trim()) {
          try {
            handleTabSocketMessage(JSON.parse(line));
          } catch {}
        }
        newline = buffer.indexOf("\n");
      }
    });
    const fail = () => {
      if (tabSocket === client) tabSocket = undefined;
      tabBindingId = undefined;
      tabLastSignature = "";
      scheduleTabReconnect();
    };
    client.on("error", fail);
    client.on("end", fail);
    client.on("close", fail);
  }

  function syncSelection() {
    if (disposed) return;
    const id = current();
    if (id !== selected) {
      selected = id;
      generation += 1;
      retryIndex = 0;
      nextSelectionAt = 0;
      blockers.clear();
      blockerChanges.clear();
      if (id) {
        state = sessionBusy(id) ? "working" : "idle";
      }
    }
    syncTabs();
    if (!id) return;
    const blockersChanged = reconcileBlockers();
    if (Date.now() < nextSelectionAt) {
      if (blockersChanged) publish();
      return;
    }
    enqueue(undefined);
    publish();
    const delay = SELECTION_RETRY_DELAYS_MS[retryIndex++];
    nextSelectionAt = delay === undefined ? Number.POSITIVE_INFINITY : Date.now() + delay;
  }

  function receive({ details: event }) {
    if (disposed) return;
    const data = event.data;
    if (data == null) return;
    if (event.type === "session.created") {
      sessions.set(data.sessionID, { id: data.sessionID, parentID: data.parentID });
    }
    if (event.type === "session.deleted") {
      const affected = data.sessionID === selected || [...blockers.values()].includes(data.sessionID);
      sessions.delete(data.sessionID);
      // Deletion is delivered after the cache can remove the session. Use
      // stored ownership rather than looking up the deleted child's ancestry.
      for (const [key, owner] of blockers) if (owner === data.sessionID) blockers.delete(key);
      for (const [key, change] of blockerChanges) {
        if (change.id === data.sessionID) blockerChanges.delete(key);
      }
      syncSelection();
      if (selected && affected) publish();
      return;
    }
    syncSelection();
    const id = event.type === "form.created" ? data.form.sessionID : data.sessionID;
    if (!selected || root(id) !== selected) return;
    switch (event.type) {
      case "permission.asked":
        changeBlocker(id, "permission", data.id, true);
        break;
      case "permission.replied":
        changeBlocker(id, "permission", data.requestID, false);
        break;
      case "form.created":
        changeBlocker(id, "form", data.form.id, true);
        break;
      case "form.replied":
      case "form.cancelled":
        changeBlocker(id, "form", data.id, false);
        break;
      case "session.execution.started":
        if (id !== selected) return;
        state = "working";
        break;
      case "session.execution.succeeded":
      case "session.execution.interrupted":
        if (id !== selected) return;
        state = "idle";
        break;
      case "session.execution.failed":
        if (id !== selected) return;
        state = "blocked";
        break;
      default:
        return;
    }
    publish();
  }

  const unsubscribe = api.data.listen(receive);
  syncSelection();
  connectTabSocket();
  const poll = setInterval(syncSelection, ROUTE_POLL_INTERVAL_MS);
  return () => {
    if (disposed) return;
    disposed = true;
    // The integration session is ending: empty the tab snapshot and release
    // agent authority while the binding is still current, so neither the
    // child rows nor the agent row linger after this TUI is gone. A fresh
    // instance re-reports both on setup; the server rejects reports from a
    // superseded binding or with a stale sequence.
    const paneId = process.env.HERDR_PANE_ID;
    if (paneId && tabBindingId) {
      void requestWithParams("pane.report_agent_tabs", {
        pane_id: paneId,
        source: SOURCE,
        agent: AGENT,
        instance_id: tabInstanceId,
        binding_id: tabBindingId,
        seq: ++tabSeq,
        active_session_id: null,
        tabs: [],
      }, () => true);
    }
    if (paneId) {
      void requestWithParams("pane.clear_agent_authority", {
        pane_id: paneId,
        source: SOURCE,
        seq: ++sequence,
      }, () => true);
    }
    tabStopped = true;
    generation += 1;
    clearTimeout(retryTimer);
    clearTimeout(tabReconnectTimer);
    tabSocket?.destroy();
    tabSocket = undefined;
    tabBindingId = undefined;
    clearInterval(poll);
    unsubscribe();
    sessions.clear();
    blockers.clear();
    blockerChanges.clear();
  };
}
