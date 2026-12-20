import { afterEach, beforeEach, expect, mock, test } from "bun:test";

const requests: unknown[] = [];
const activeDisposers: Array<() => void> = [];
const requestWaiters: Array<() => void> = [];
const stateWaiters: Array<() => void> = [];
let importCounter = 0;
let holdConnections = false;
let failConnections = false;
let grantTabBinding = false;
let dropNextTabResultReport = false;
const connections: Array<() => void> = [];
const subscriptionClients: Array<{ pushData: (text: string) => void }> = [];
const subscriptionRequests: unknown[] = [];

mock.module("node:net", () => ({
  default: {
    createConnection(_path: string, onConnect: () => void) {
      const handlers = new Map<string, () => void>();
      const client = {
        destroyed: false,
        write(input: string) {
          if (client.destroyed) return;
          const request = JSON.parse(input.trim());
          if (isRecord(request) && request.method === "events.subscribe") {
            subscriptionClients.push(client);
            subscriptionRequests.push(request);
            if (grantTabBinding) {
              const params = isRecord(request.params) ? request.params : {};
              const subscriptions = Array.isArray(params.subscriptions) ? params.subscriptions : [];
              const sub = isRecord(subscriptions[0]) ? subscriptions[0] : {};
              queueMicrotask(() => client.pushData(`${JSON.stringify({
                id: request.id,
                result: {
                  agent_tab_bindings: [{
                    pane_id: sub.pane_id,
                    instance_id: sub.instance_id,
                    binding_id: "test-binding",
                  }],
                },
              })}\n`));
            }
            return;
          }
          requests.push(request);
          if (isRecord(request) && isRecord(request.params) && request.params.state !== undefined) {
            stateWaiters.shift()?.();
          }
          requestWaiters.shift()?.();
          if (dropNextTabResultReport && request.method === "pane.report_agent_tabs" &&
              isRecord(request.params) && request.params.result !== undefined) {
            dropNextTabResultReport = false;
            queueMicrotask(() => client.emit("close"));
            return;
          }
          queueMicrotask(() => client.emit("data"));
        },
        setTimeout() {},
        on(event: string, handler: () => void) {
          handlers.set(event, handler);
        },
        destroy() {
          client.destroyed = true;
        },
        pushData(text: string) {
          const handler = handlers.get("data") as ((chunk: Buffer) => void) | undefined;
          handler?.(Buffer.from(text));
        },
        emit(event: string) {
          handlers.get(event)?.();
        },
      };
      if (holdConnections) connections.push(onConnect);
      else if (failConnections) queueMicrotask(() => client.emit("error"));
      else queueMicrotask(onConnect);
      return client;
    },
  },
}));

beforeEach(() => {
  requests.length = 0;
  requestWaiters.length = 0;
  stateWaiters.length = 0;
  holdConnections = false;
  failConnections = false;
  grantTabBinding = false;
  dropNextTabResultReport = false;
  connections.length = 0;
  subscriptionClients.length = 0;
  subscriptionRequests.length = 0;
  process.env.HERDR_ENV = "1";
  process.env.HERDR_SOCKET_PATH = "test.sock";
  process.env.HERDR_PANE_ID = "test:p1";
});

afterEach(() => {
  for (const dispose of activeDisposers.splice(0)) {
    dispose();
  }
});

async function loadPlugin() {
  importCounter += 1;
  const module = await import(`./herdr-tui-session.js?test=${importCounter}`);
  return module.default;
}

function fakeApi() {
  const sessions = new Map<string, { id: string; parentID?: string }>();
  const statuses: Record<string, { type: string }> = {};
  const permissions: Array<{ id: string; sessionID: string; tool?: { messageID: string; callID: string } }> = [];
  const questions: typeof permissions = [];
  const messages = new Map<string, { info?: { error?: { name: string } }; parts: Array<object> }>();
  const listeners = new Map<string, Set<(event: object) => void>>();
  const calls: string[] = [];
  let current: { name: string; params?: { sessionID: string } } = { name: "home" };
  let dispose: (() => void) | undefined;
  activeDisposers.push(() => dispose?.());

  return {
    statuses, permissions, questions, messages, listeners, calls,
    emit(type: string, properties: object) {
      for (const receive of listeners.get(type) ?? []) receive({ type, properties });
    },
    api: {
      client: {
        session: {
          async get({ sessionID }: { sessionID: string }) {
            calls.push(`get:${sessionID}`);
            const data = sessions.get(sessionID);
            if (!data) throw new Error("session not found");
            return { data };
          },
          async status() { calls.push("status"); return { data: { ...statuses } }; },
          async message({ messageID }: { sessionID: string; messageID: string }) {
            calls.push(`message:${messageID}`);
            const data = messages.get(messageID);
            if (!data) throw new Error("message unavailable");
            return { data };
          },
        },
        permission: { async list() { return { data: [...permissions] }; } },
        question: { async list() { return { data: [...questions] }; } },
      },
      event: {
        on(type: string, receive: (event: object) => void) {
          if (!listeners.has(type)) listeners.set(type, new Set());
          listeners.get(type)!.add(receive);
          return () => listeners.get(type)!.delete(receive);
        },
      },
      route: {
        get current() {
          return current;
        },
      },
      state: {
        session: {
          get(sessionID: string) {
            return sessions.get(sessionID);
          },
        },
      },
      lifecycle: {
        onDispose(handler: () => void) {
          dispose = handler;
          return () => {};
        },
      },
    },
    addSession(session: { id: string; parentID?: string }) {
      sessions.set(session.id, session);
    },
    select(sessionID: string) {
      current = { name: "session", params: { sessionID } };
    },
    home() { current = { name: "home" }; },
    dispose() {
      dispose?.();
    },
  };
}

function waitForNextRequest(): Promise<void> {
  return new Promise((resolve) => requestWaiters.push(resolve));
}

function waitForStateReport(): Promise<void> {
  return new Promise((resolve) => stateWaiters.push(resolve));
}

test("reports a root session when only the local route changes", async () => {
  const plugin = await loadPlugin();
  const tui = fakeApi();
  tui.addSession({ id: "session-a" });
  await plugin.tui(tui.api);

  const dispatched = waitForNextRequest();
  tui.select("session-a");
  await dispatched;

  expect(requests).toHaveLength(1);
  expect(requestParam(requests[0], "agent_session_id")).toBe("session-a");
  expect(requestParam(requests[0], "session_start_source")).toBe("select");
  expect(requestParam(requests[0], "seq")).toBeUndefined();
});

test("retries an initial selection while Herdr detects the process", async () => {
  const plugin = await loadPlugin();
  const tui = fakeApi();
  tui.addSession({ id: "session-a" });
  tui.select("session-a");

  await plugin.tui(tui.api);
  await new Promise((resolve) => setTimeout(resolve, 125));

  const selections = requests.filter((request) => requestParam(request, "state") === undefined);
  expect(selections.length).toBeGreaterThanOrEqual(2);
  expect(selections.every((request) => requestParam(request, "agent_session_id") === "session-a")).toBe(true);
});

test("does not report root sessions not selected by this TUI", async () => {
  const plugin = await loadPlugin();
  const tui = fakeApi();
  tui.addSession({ id: "session-a" });
  tui.addSession({ id: "session-b" });
  tui.select("session-a");
  await plugin.tui(tui.api);

  await new Promise((resolve) => setTimeout(resolve, 125));

  expect(requests.length).toBeGreaterThan(0);
  expect(requests.every((request) => requestParam(request, "agent_session_id") === "session-a")).toBe(
    true,
  );
});

test("does not replace the root session with a selected child session", async () => {
  const plugin = await loadPlugin();
  const tui = fakeApi();
  tui.addSession({ id: "root-session" });
  tui.addSession({ id: "child-session", parentID: "root-session" });
  tui.select("root-session");
  await plugin.tui(tui.api);
  await flushReports();

  tui.select("child-session");
  await new Promise((resolve) => setTimeout(resolve, 125));

  expect(requests.length).toBeGreaterThan(0);
  expect(requests.every((r) => requestParam(r, "agent_session_id") === "root-session")).toBe(true);
});

test("stops route polling when the TUI plugin is disposed", async () => {
  const plugin = await loadPlugin();
  const tui = fakeApi();
  tui.addSession({ id: "session-a" });
  await plugin.tui(tui.api);
  tui.dispose();
  tui.select("session-a");

  await new Promise((resolve) => setTimeout(resolve, 125));

  // The only request a disposed plugin may still make is the authority
  // clear below; route polling must not resume afterwards.
  expect(requests.filter((request) =>
    isRecord(request) && request.method !== "pane.clear_agent_authority"
  )).toHaveLength(0);
});

test("clears agent authority when the TUI plugin is disposed", async () => {
  const plugin = await loadPlugin();
  const tui = fakeApi();
  tui.addSession({ id: "session-a" });
  tui.select("session-a");
  await plugin.tui(tui.api);
  await flushReports();

  const clears = () => requests.filter((request) =>
    isRecord(request) && request.method === "pane.clear_agent_authority"
  );
  expect(clears()).toHaveLength(0);
  tui.dispose();
  await waitFor(() => clears().length > 0);
  const params = requestParam(clears().at(-1), "pane_id") ? (clears().at(-1) as { params: Record<string, unknown> }).params : {};
  expect(params.pane_id).toBe("test:p1");
  expect(params.source).toBe("herdr:opencode");
  expect(typeof params.seq).toBe("number");
});

function requestParam(request: unknown, name: string): unknown {
  if (!isRecord(request) || !isRecord(request.params)) {
    return undefined;
  }
  return request.params[name];
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function v2Api() {
  const sessions = new Map([
    ["a", { id: "a" }],
    ["b", { id: "b" }],
    ["child", { id: "child", parentID: "a" }],
  ]);
  let route = { type: "session", sessionID: "a" };
  const listeners = new Set<(event: unknown) => void>();
  const permissions = new Map<string, Array<{ id: string }> | undefined>();
  const forms = new Map<string, Array<{ id: string }> | undefined>();
  const statuses = new Map<string, unknown>();
  return {
    api: {
      ui: { router: { current: () => route } },
      data: {
        session: {
          get: (id: string) => sessions.get(id),
          family: () => [...sessions.keys()].filter((id) => id !== "grandchild"),
          status: (id: string) => statuses.get(id) ?? "idle",
          permission: { list: (id: string) => permissions.get(id) },
          form: { list: (id: string) => forms.get(id) },
        },
        listen: (handler: (event: unknown) => void) => {
          listeners.add(handler);
          return () => listeners.delete(handler);
        },
      },
    },
    select(sessionID: string) { route = { type: "session", sessionID }; },
    home() { route = { type: "home", sessionID: "" }; },
    emit(type: string, data?: object) {
      for (const listener of listeners) listener({ details: { type, data } });
    },
    listeners,
    sessions,
    permissions,
    forms,
    statuses,
  };
}

const flushReports = () => new Promise((resolve) => setTimeout(resolve, 10));
const states = () => requests.filter((r) => requestParam(r, "state") !== undefined)
  .map((r) => requestParam(r, "state"));

function familyApi() {
  const tui = fakeApi();
  tui.addSession({ id: "root" });
  tui.addSession({ id: "child", parentID: "root" });
  tui.addSession({ id: "sibling", parentID: "root" });
  tui.addSession({ id: "grandchild", parentID: "child" });
  tui.addSession({ id: "other" });
  tui.select("root");
  return tui;
}

test("V1 hydrates active descendants and keeps working until the whole family settles", async () => {
  const tui = familyApi();
  tui.statuses.child = { type: "busy" };
  tui.statuses.grandchild = { type: "retry" };
  tui.statuses.other = { type: "busy" };
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  expect(states().at(-1)).toBe("working");
  tui.emit("session.status", { sessionID: "child", status: { type: "idle" } });
  await flushReports();
  expect(states().at(-1)).toBe("working");
  tui.emit("session.status", { sessionID: "grandchild", status: { type: "idle" } });
  await flushReports();
  expect(states().at(-1)).toBe("idle");
  expect(requests.every((r) => requestParam(r, "agent_session_id") === "root")).toBe(true);
});

test("V1 retains sibling blockers and cancellation does not finish an active parent", async () => {
  const tui = familyApi();
  tui.statuses.root = { type: "busy" };
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  tui.emit("permission.asked", { id: "p", sessionID: "child" });
  tui.emit("question.asked", { id: "q", sessionID: "sibling", tool: { messageID: "m", callID: "call" } });
  await flushReports();
  expect(states().at(-1)).toBe("blocked");
  tui.emit("permission.replied", { requestID: "p", sessionID: "child" });
  await flushReports();
  expect(states().at(-1)).toBe("blocked");
  tui.emit("session.idle", { sessionID: "sibling" });
  await flushReports();
  expect(states().at(-1)).toBe("blocked");
  tui.emit("message.part.updated", { part: {
    type: "tool", sessionID: "sibling", messageID: "m", callID: "call", state: { status: "error" },
  } });
  await flushReports();
  expect(states().at(-1)).toBe("working");
  tui.emit("session.idle", { sessionID: "root" });
  await flushReports();
  expect(states().at(-1)).toBe("idle");
});

test("V1 hydration rejects aborted tool requests even if their session is busy again", async () => {
  for (const kind of ["permissions", "questions"] as const) {
    const tui = familyApi();
    tui.statuses.child = { type: "busy" };
    tui[kind].push({ id: "stale", sessionID: "child", tool: { messageID: "m", callID: "call" } });
    tui.messages.set("m", { info: { error: { name: "MessageAbortedError" } }, parts: [
      { type: "tool", callID: "call", state: { status: "error" } },
    ] });
    await (await loadPlugin()).tui(tui.api);
    await flushReports();
    expect(states().at(-1)).toBe("working");
    tui.dispose();
  }
});

test("V1 validates pending tools instead of assuming an idle owner has no requests", async () => {
  const tui = familyApi();
  tui.permissions.push({ id: "pending", sessionID: "child", tool: { messageID: "m", callID: "call" } });
  tui.messages.set("m", { parts: [{ type: "tool", callID: "call", state: { status: "running" } }] });
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  expect(states().at(-1)).toBe("blocked");
  tui.emit("message.part.updated", { part: {
    type: "tool", sessionID: "child", messageID: "m", callID: "call", state: { status: "error" },
  } });
  await flushReports();
  expect(states().at(-1)).toBe("idle");
});

test("V1 replays completion and replies over a late initial snapshot", async () => {
  const tui = familyApi();
  let resolveStatus!: (result: { data: Record<string, { type: string }> }) => void;
  tui.api.client.session.status = () => new Promise((resolve) => { resolveStatus = resolve; });
  tui.permissions.push({ id: "p", sessionID: "child" });
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  expect(states()).not.toContain("idle");
  tui.emit("session.idle", { sessionID: "child" });
  tui.emit("permission.replied", { sessionID: "child", requestID: "p" });
  resolveStatus({ data: { child: { type: "busy" } } });
  await flushReports();
  expect(states().at(-1)).toBe("idle");
});

test("V1 retains replies received between failed hydration and its retry", async () => {
  const tui = familyApi();
  tui.permissions.push({ id: "p", sessionID: "child" });
  const status = tui.api.client.session.status;
  tui.api.client.session.status = async () => {
    tui.api.client.session.status = status;
    throw new Error("temporarily unavailable");
  };
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  tui.emit("permission.replied", { sessionID: "child", requestID: "p" });
  await new Promise((resolve) => setTimeout(resolve, 650));
  expect(states().at(-1)).toBe("idle");
  expect(states()).not.toContain("blocked");
});

test("V1 deleted sessions cannot return through a late hydration snapshot", async () => {
  const tui = familyApi();
  let resolveStatus!: (result: { data: Record<string, { type: string }> }) => void;
  tui.api.client.session.status = () => new Promise((resolve) => { resolveStatus = resolve; });
  tui.permissions.push({ id: "p", sessionID: "child" });
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  tui.emit("session.deleted", { info: { id: "child", parentID: "root" } });
  resolveStatus({ data: { child: { type: "busy" } } });
  await flushReports();
  expect(states().at(-1)).toBe("idle");
});

test("V1 ignores stale hydration across A/B/A route changes and disposal", async () => {
  const tui = familyApi();
  let resolveOld!: (result: { data: Record<string, { type: string }> }) => void;
  const status = tui.api.client.session.status;
  tui.api.client.session.status = () => {
    tui.api.client.session.status = status;
    return new Promise((resolve) => { resolveOld = resolve; });
  };
  await (await loadPlugin()).tui(tui.api);
  tui.select("other");
  tui.emit("session.updated", { info: { id: "other" } });
  await flushReports();
  tui.select("root");
  tui.emit("session.updated", { info: { id: "root" } });
  await flushReports();
  requests.length = 0;
  resolveOld({ data: { root: { type: "busy" } } });
  await flushReports();
  expect(states()).not.toContain("working");
  tui.dispose();
  expect([...tui.listeners.values()].every((set) => set.size === 0)).toBe(true);
});

test("V1 a directly attached child owns its descendants, not its parent or siblings", async () => {
  const tui = familyApi();
  tui.select("child");
  tui.statuses.root = { type: "busy" };
  tui.statuses.sibling = { type: "busy" };
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  expect(states().at(-1)).toBe("idle");
  tui.emit("session.status", { sessionID: "grandchild", status: { type: "busy" } });
  await flushReports();
  expect(states().at(-1)).toBe("working");
  tui.select("grandchild");
  tui.emit("session.updated", { info: { id: "grandchild", parentID: "child" } });
  await flushReports();
  expect(requests.every((r) => requestParam(r, "agent_session_id") === "child")).toBe(true);
});

test("V1 a terminal tool event during hydration cannot revive a cancelled blocker", async () => {
  const tui = familyApi();
  tui.questions.push({ id: "q", sessionID: "child", tool: { messageID: "m", callID: "call" } });
  let resolveMessage!: (result: { data: { parts: Array<object> } }) => void;
  tui.api.client.session.message = () => new Promise((resolve) => { resolveMessage = resolve; });
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  tui.emit("message.part.updated", { part: {
    type: "tool", sessionID: "child", messageID: "m", callID: "call", state: { status: "error" },
  } });
  resolveMessage({ data: { parts: [{ type: "tool", callID: "call", state: { status: "running" } }] } });
  await flushReports();
  expect(states().at(-1)).toBe("idle");
});

test("V1 unknown tool evidence remains blocked and retries failed message reads", async () => {
  const tui = familyApi();
  tui.permissions.push({ id: "p", sessionID: "child", tool: { messageID: "m", callID: "call" } });
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  expect(states().at(-1)).toBe("blocked");
  tui.messages.set("m", { parts: [{ type: "tool", callID: "call", state: { status: "error" } }] });
  await new Promise((resolve) => setTimeout(resolve, 650));
  expect(states().at(-1)).toBe("idle");
});

test("V1 request validation matches the exact tool and deduplicates message reads", async () => {
  const tui = familyApi();
  tui.permissions.push({ id: "p", sessionID: "child", tool: { messageID: "m", callID: "running" } });
  tui.questions.push({ id: "q", sessionID: "child", tool: { messageID: "m", callID: "finished" } });
  tui.messages.set("m", { parts: [
    { type: "tool", callID: "running", state: { status: "running" } },
    { type: "tool", callID: "finished", state: { status: "completed" } },
  ] });
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  expect(states().at(-1)).toBe("blocked");
  expect(tui.calls.filter((call) => call === "message:m")).toHaveLength(1);
  tui.emit("permission.replied", { sessionID: "child", requestID: "p" });
  await flushReports();
  expect(states().at(-1)).toBe("idle");
});

test("V1 reselecting an aborted request does not resurrect it or poll completed tools", async () => {
  const tui = familyApi();
  tui.permissions.push({ id: "p", sessionID: "child", tool: { messageID: "m", callID: "call" } });
  tui.messages.set("m", { parts: [{ type: "tool", callID: "call", state: { status: "error" } }] });
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  tui.select("other");
  tui.emit("session.updated", { info: { id: "other" } });
  await flushReports();
  tui.select("root");
  tui.emit("session.updated", { info: { id: "root" } });
  await flushReports();
  expect(states()).not.toContain("blocked");
  const reads = tui.calls.length;
  await new Promise((resolve) => setTimeout(resolve, 650));
  expect(tui.calls).toHaveLength(reads);
});

test("V1 home and selected-session deletion settle authority and retry a dropped idle report", async () => {
  for (const action of ["home", "delete"]) {
    const tui = familyApi();
    tui.statuses.root = { type: "busy" };
    await (await loadPlugin()).tui(tui.api);
    await flushReports();
    expect(states().at(-1)).toBe("working");
    failConnections = true;
    if (action === "home") {
      tui.home();
      tui.emit("session.updated", { info: { id: "root" } });
    } else tui.emit("session.deleted", { info: { id: "root" } });
    await flushReports();
    failConnections = false;
    await new Promise((resolve) => setTimeout(resolve, 650));
    expect(states().at(-1)).toBe("idle");
    tui.dispose();
  }
});

test("V1 a delayed home settlement cannot overwrite the next selected session", async () => {
  const tui = familyApi();
  tui.statuses.root = { type: "busy" };
  await (await loadPlugin()).tui(tui.api);
  await flushReports();
  requests.length = 0;
  holdConnections = true;
  tui.home();
  tui.emit("session.updated", { info: { id: "root" } });
  await flushReports();
  expect(connections.length).toBeGreaterThan(0);
  tui.select("other");
  tui.emit("session.updated", { info: { id: "other" } });
  holdConnections = false;
  for (const connect of connections.splice(0)) connect();
  await flushReports();
  expect(requests.length).toBeGreaterThan(0);
  expect(requests.every((r) => requestParam(r, "agent_session_id") === "other")).toBe(true);
  expect(states().at(-1)).toBe("idle");
});

test("V2 ignores events without data", async () => {
  const plugin = await loadPlugin();
  const tui = v2Api();
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await flushReports();
  requests.length = 0;
  expect(() => tui.emit("legacy.event")).not.toThrow();
  tui.emit("session.execution.started", { sessionID: "a" });
  await flushReports();
  expect(states()).toEqual(["working"]);
});

test("V2 completes and interrupts without legacy idle events", async () => {
  for (const terminal of ["succeeded", "interrupted", "failed"]) {
    const plugin = await loadPlugin();
    const tui = v2Api();
    const dispose = await plugin.setup(tui.api);
    activeDisposers.push(dispose);
    await flushReports();
    requests.length = 0;
    tui.emit("session.execution.started", { sessionID: "a" });
    tui.emit(`session.execution.${terminal}`, { sessionID: "a" });
    await flushReports();
    expect(states()).toEqual(["working", terminal === "failed" ? "blocked" : "idle"]);
    dispose();
  }
});

test("V2 aggregates root and child blockers and ignores other roots and child completion", async () => {
  const plugin = await loadPlugin();
  const tui = v2Api();
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await flushReports();
  requests.length = 0;
  tui.emit("session.execution.started", { sessionID: "a" });
  tui.emit("permission.asked", { sessionID: "a", id: "permission-a" });
  tui.emit("form.created", { form: { sessionID: "child", id: "form-child" } });
  tui.emit("permission.replied", { sessionID: "a", requestID: "permission-a" });
  tui.emit("session.execution.succeeded", { sessionID: "child" });
  tui.emit("session.execution.started", { sessionID: "b" });
  tui.emit("permission.asked", { sessionID: "b", id: "other" });
  await flushReports();
  expect(states().at(-1)).toBe("blocked");
  expect(requests.every((r) => requestParam(r, "agent_session_id") === "a")).toBe(true);
  tui.emit("form.cancelled", { sessionID: "child", id: "form-child" });
  tui.emit("session.execution.succeeded", { sessionID: "a" });
  await flushReports();
  expect(states().slice(-2)).toEqual(["working", "idle"]);
});

test("V2 reports working while a descendant runs and blocked wins over it", async () => {
  const plugin = await loadPlugin();
  const tui = v2Api();
  tui.statuses.set("child", { type: "busy" });
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await waitFor(() => states().at(-1) === "working");

  tui.statuses.set("child", "idle");
  await waitFor(() => states().at(-1) === "idle");

  // Root turn finished; a detached grandchild (absent from family())
  // keeps the root working through the sessions parentID chain.
  tui.emit("session.execution.succeeded", { sessionID: "a" });
  tui.sessions.set("grandchild", { id: "grandchild", parentID: "child" });
  tui.emit("session.created", { sessionID: "grandchild", parentID: "child" });
  tui.statuses.set("grandchild", { type: "busy" });
  await waitFor(() => states().at(-1) === "working");

  tui.emit("permission.asked", { sessionID: "a", id: "perm-a" });
  await waitFor(() => states().at(-1) === "blocked");
  tui.emit("permission.replied", { sessionID: "a", requestID: "perm-a" });
  await waitFor(() => states().at(-1) === "working");

  tui.statuses.set("grandchild", { type: "idle" });
  await waitFor(() => states().at(-1) === "idle");
  dispose();
});

test("V2 tab state is working while a descendant runs", async () => {
  grantTabBinding = true;
  const plugin = await loadPlugin();
  const tui = v2TabsApi();
  tui.statuses.set("a", "idle");
  tui.statuses.set("child", { type: "busy" });
  tui.setTabs([
    { sessionID: "a", active: true, busy: false },
    { sessionID: "b", active: false, busy: false },
  ]);
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  const tabAState = () => tabReportParams(tabReports().at(-1)).tabs?.[0]?.state;
  await waitFor(() => tabAState() === "working");

  tui.statuses.set("child", "idle");
  await waitFor(() => tabAState() === "idle");

  // Root turn finished; the detached grandchild (not in family())
  // still keeps the tab working via the sessions parentID chain.
  tui.emit("session.execution.succeeded", { sessionID: "a" });
  tui.sessions.set("grandchild", { id: "grandchild", parentID: "child", title: "Grandkid" });
  tui.emit("session.created", { sessionID: "grandchild", parentID: "child" });
  tui.statuses.set("grandchild", { type: "busy" });
  await waitFor(() => tabAState() === "working");

  tui.permissions.set("a", [{ id: "perm-a" }]);
  await waitFor(() => tabAState() === "blocked");
  tui.permissions.set("a", []);
  await waitFor(() => tabAState() === "working");
  dispose();
});

test("V2 discards queued reports after selection changes and stops on disposal", async () => {
  const plugin = await loadPlugin();
  const tui = v2Api();
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await flushReports();
  requests.length = 0;
  tui.emit("session.execution.started", { sessionID: "a" });
  tui.select("b");
  tui.emit("session.execution.started", { sessionID: "b" });
  await flushReports();
  expect(requests.every((r) => requestParam(r, "agent_session_id") === "b")).toBe(true);
  requests.length = 0;
  tui.emit("session.execution.succeeded", { sessionID: "b" });
  tui.home();
  await flushReports();
  expect(requests).toHaveLength(0);
  dispose();
  expect(tui.listeners.size).toBe(0);
  tui.select("a");
  await new Promise((resolve) => setTimeout(resolve, 250));
  // Only the disposal-time authority clear may be written; no queued or
  // post-disposal state report may follow it.
  expect(requests.filter((request) =>
    isRecord(request) && request.method !== "pane.clear_agent_authority"
  )).toHaveLength(0);
});

test("V2 reconciles late blocker hydration without reviving an already-replied request", async () => {
  const plugin = await loadPlugin();
  const tui = v2Api();
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await flushReports();
  tui.permissions.set("child", [{ id: "late" }]);
  await waitForStateReport();
  expect(states().at(-1)).toBe("blocked");
  tui.emit("permission.replied", { sessionID: "child", requestID: "late" });
  await waitForStateReport();
  expect(states().at(-1)).toBe("idle");
  tui.permissions.set("child", []);
  tui.forms.set("child", [{ id: "second" }]);
  await waitForStateReport();
  expect(states().at(-1)).toBe("blocked");
  tui.sessions.delete("child");
  tui.emit("session.deleted", { sessionID: "child" });
  await flushReports();
  expect(states().at(-1)).toBe("idle");
});

test("V2 never writes a delayed connection after disposal or a session switch", async () => {
  for (const action of ["dispose", "switch"]) {
    const plugin = await loadPlugin();
    const tui = v2Api();
    holdConnections = true;
    requests.length = 0;
    const dispose = await plugin.setup(tui.api);
    activeDisposers.push(dispose);
    await flushReports();
    expect(connections.length).toBeGreaterThan(0);
    if (action === "dispose") dispose();
    else tui.select("b");
    holdConnections = false;
    for (const connect of connections.splice(0)) connect();
    await flushReports();
    // Delayed state reports are discarded; a disposal may still write its
    // authority clear once the held connections are released.
    expect(requests.filter((request) =>
      isRecord(request) && request.method !== "pane.clear_agent_authority"
    )).toHaveLength(0);
    dispose();
  }
});

test("V2 settles a connection that never completes", async () => {
  const plugin = await loadPlugin();
  const tui = v2Api();
  holdConnections = true;
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  const started = Date.now();
  while (connections.length <= 1 && Date.now() - started < 2_000) {
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  expect(connections.length).toBeGreaterThan(1);
  dispose();
});

test("V2 resends the latest state after a failed delivery", async () => {
  const plugin = await loadPlugin();
  const tui = v2Api();
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await flushReports();
  // Exhaust the selection retry schedule so only the event report remains.
  await new Promise((resolve) => setTimeout(resolve, 1_600));
  requests.length = 0;
  tui.emit("session.execution.started", { sessionID: "a" });
  await flushReports();
  failConnections = true;
  tui.emit("session.execution.succeeded", { sessionID: "a" });
  const resend = waitForStateReport();
  await new Promise((resolve) => setTimeout(resolve, 700));
  failConnections = false;
  await resend;
  expect(states().at(-1)).toBe("idle");
  dispose();
});

function v2TabsApi() {
  const sessions = new Map([
    ["a", { id: "a", title: "Alpha" }],
    ["b", { id: "b", title: "Beta" }],
    ["child", { id: "child", parentID: "a", title: "Kid" }],
  ]);
  let route = { type: "session", sessionID: "a" };
  let tabs = [
    { sessionID: "a", active: true, busy: true },
    { sessionID: "b", active: false, busy: false },
  ];
  const listeners = new Set<(event: unknown) => void>();
  const permissions = new Map<string, Array<{ id: string }> | undefined>();
  const forms = new Map<string, Array<{ id: string }> | undefined>();
  const statuses = new Map<string, unknown>([["a", "running"], ["b", "idle"]]);
  const jobs = new Map<string, unknown[]>();
  const focusCalls: string[] = [];
  return {
    api: {
      ui: {
        router: { current: () => route },
        tabs: {
          enabled: () => true,
          list: () => tabs,
          focus: (sessionID: string) => {
            focusCalls.push(sessionID);
            if (!tabs.some((tab) => tab.sessionID === sessionID)) return false;
            tabs = tabs.map((tab) => ({ ...tab, active: tab.sessionID === sessionID }));
            route = { type: "session", sessionID };
            return true;
          },
        },
      },
      data: {
        session: {
          get: (id: string) => sessions.get(id),
          family: (id: string) => id === "a" ? ["a", "child"] : [id],
          status: (id: string) => statuses.get(id) ?? "idle",
          permission: { list: (id: string) => permissions.get(id) },
          form: { list: (id: string) => forms.get(id) },
        },
        listen: (handler: (event: unknown) => void) => {
          listeners.add(handler);
          return () => listeners.delete(handler);
        },
        job: {
          list: (id: string) => jobs.get(id) ?? [],
        },
      },
    },
    focusCalls,
    sessions,
    permissions,
    forms,
    statuses,
    jobs,
    emit(type: string, data?: object) {
      for (const listener of listeners) listener({ details: { type, data } });
    },
    setTabs(next: typeof tabs) { tabs = next; },
    pushSubscription(message: unknown) {
      subscriptionClients.at(-1)?.pushData(`${JSON.stringify(message)}\n`);
    },
    subscriptionInstanceID() {
      const request = subscriptionRequests.at(-1);
      if (!isRecord(request) || !isRecord(request.params)) return undefined;
      const subscriptions = request.params.subscriptions;
      if (!Array.isArray(subscriptions) || !isRecord(subscriptions[0])) return undefined;
      return subscriptions[0].instance_id;
    },
  };
}

const tabReports = () => requests.filter(
  (request) => isRecord(request) && request.method === "pane.report_agent_tabs",
);
const tabReportParams = (request: unknown) =>
  isRecord(request) && isRecord(request.params) ? request.params : {};
async function waitFor(predicate: () => boolean, timeoutMs = 3000) {
  const started = Date.now();
  while (!predicate()) {
    if (Date.now() - started > timeoutMs) throw new Error("waitFor timed out");
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
}

test("V2 reports all root tabs with titles, states, and the active session", async () => {
  grantTabBinding = true;
  const plugin = await loadPlugin();
  const tui = v2TabsApi();
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await waitFor(() => tabReports().length > 0);
  const params = tabReportParams(tabReports().at(-1));
  expect(params.active_session_id).toBe("a");
  expect(params.tabs).toEqual([
    { session_id: "a", title: "Alpha", state: "working" },
    { session_id: "b", title: "Beta", state: "idle" },
  ]);
  expect(params.instance_id).toBe(tui.subscriptionInstanceID());
  expect(params.binding_id).toBe("test-binding");
  expect(typeof params.seq).toBe("number");
  expect(params.pane_id).toBe("test:p1");
  dispose();
});

test("V2 counts a running subagent job as working and unread completion as done", async () => {
  grantTabBinding = true;
  const plugin = await loadPlugin();
  const tui = v2TabsApi();
  // Screenshot case: root and its child session both report idle, but a
  // subagent job is still running under the root (native footer shows
  // "1 subagent"); the other tab finished with an unread completion.
  tui.statuses.set("a", "idle");
  tui.jobs.set("a", [{
    kind: "subagent", status: "running", sessionID: "a",
    childSessionID: "child", agent: "pdca-orchestrator", description: "work",
  }]);
  tui.setTabs([
    { sessionID: "a", active: true },
    { sessionID: "b", active: false, unread: "activity" },
  ]);
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await waitFor(() => tabReports().length > 0);
  let params = tabReportParams(tabReports().at(-1));
  expect(params.tabs).toEqual([
    { session_id: "a", title: "Alpha", state: "working" },
    { session_id: "b", title: "Beta", state: "done" },
  ]);

  // Job completed: no longer working; unread error surfaces as blocked.
  tui.jobs.set("a", [{
    kind: "subagent", status: "completed", sessionID: "a",
    childSessionID: "child", agent: "pdca-orchestrator", description: "work",
  }]);
  tui.setTabs([
    { sessionID: "a", active: true },
    { sessionID: "b", active: false, unread: "error" },
  ]);
  await waitFor(() => {
    const latest = tabReportParams(tabReports().at(-1));
    return Array.isArray(latest.tabs) &&
      (latest.tabs as Array<{ state: string }>).some((tab) => tab.state === "blocked");
  });
  params = tabReportParams(tabReports().at(-1));
  expect(params.tabs).toEqual([
    { session_id: "a", title: "Alpha", state: "idle" },
    { session_id: "b", title: "Beta", state: "blocked" },
  ]);

  // The child session ended its turn (idle) while a background shell job
  // it launched is still running: the native footer still counts the
  // subagent active, so the tab stays working.
  tui.jobs.set("child", [{
    kind: "shell", status: "running", sessionID: "child",
    shellID: "sh-1", command: "sleep 60",
  }]);
  await waitFor(() => {
    const latest = tabReportParams(tabReports().at(-1));
    return Array.isArray(latest.tabs) &&
      (latest.tabs as Array<{ state: string }>)[0]?.state === "working";
  });
  params = tabReportParams(tabReports().at(-1));
  expect(params.tabs).toEqual([
    { session_id: "a", title: "Alpha", state: "working" },
    { session_id: "b", title: "Beta", state: "blocked" },
  ]);
  dispose();
});

test("V2 blocks on pending permission and focuses only via ui.tabs.focus", async () => {
  grantTabBinding = true;
  const plugin = await loadPlugin();
  const tui = v2TabsApi();
  tui.permissions.set("b", [{ id: "perm-b" }]);
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await waitFor(() => tabReports().length > 0);
  const blocked = tabReportParams(tabReports().at(-1));
  expect(blocked.tabs).toEqual([
    { session_id: "a", title: "Alpha", state: "working" },
    { session_id: "b", title: "Beta", state: "blocked" },
  ]);
  // A request addressed to a stale binding is ignored entirely.
  tui.pushSubscription({
    event: "pane.agent_tab_focus_requested",
    data: {
      pane_id: "test:p1", instance_id: tui.subscriptionInstanceID(),
      binding_id: "stale-binding", session_id: "b", request_id: "req-stale",
    },
  });
  await new Promise((resolve) => setTimeout(resolve, 150));
  expect(tui.focusCalls).toEqual([]);
  tui.pushSubscription({
    event: "pane.agent_tab_focus_requested",
    data: {
      pane_id: "test:p1", instance_id: tui.subscriptionInstanceID(),
      binding_id: "test-binding", session_id: "b", request_id: "req-1",
    },
  });
  await waitFor(() => tabReports().some(
    (report) => tabReportParams(report).result?.request_id === "req-1",
  ));
  expect(tui.focusCalls).toEqual(["b"]);
  const confirmed = tabReports()
    .map(tabReportParams)
    .find((params) => params.result?.request_id === "req-1");
  expect(confirmed?.result).toEqual({ request_id: "req-1", outcome: "focused" });
  expect(confirmed?.active_session_id).toBe("b");
  dispose();
});

test("V2 answers failed for a closed tab and never calls focus", async () => {
  grantTabBinding = true;
  const plugin = await loadPlugin();
  const tui = v2TabsApi();
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await waitFor(() => tabReports().length > 0);
  tui.pushSubscription({
    event: "pane.agent_tab_focus_requested",
    data: {
      pane_id: "test:p1", instance_id: tui.subscriptionInstanceID(),
      binding_id: "test-binding", session_id: "gone", request_id: "req-2",
    },
  });
  await waitFor(() => tabReports().some(
    (report) => tabReportParams(report).result?.request_id === "req-2",
  ));
  expect(tui.focusCalls).toEqual([]);
  const failed = tabReports()
    .map(tabReportParams)
    .find((params) => params.result?.request_id === "req-2");
  expect(failed?.result).toEqual({ request_id: "req-2", outcome: "failed" });
  dispose();
});

test("V2 retries a focus result report whose delivery fails", async () => {
  grantTabBinding = true;
  const plugin = await loadPlugin();
  const tui = v2TabsApi();
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await waitFor(() => tabReports().length > 0);
  // The socket drops the first result report without an ack (the 500ms
  // settle timeout under load); the result must be resent, not abandoned,
  // or the client times out with "OpenCode tab unavailable".
  dropNextTabResultReport = true;
  tui.pushSubscription({
    event: "pane.agent_tab_focus_requested",
    data: {
      pane_id: "test:p1", instance_id: tui.subscriptionInstanceID(),
      binding_id: "test-binding", session_id: "b", request_id: "req-retry",
    },
  });
  await waitFor(() => tabReports().filter(
    (report) => tabReportParams(report).result?.request_id === "req-retry",
  ).length >= 2);
  const results = tabReports()
    .map(tabReportParams)
    .filter((params) => params.result?.request_id === "req-retry");
  expect(results).toHaveLength(2);
  expect(results[0].result).toEqual({ request_id: "req-retry", outcome: "focused" });
  expect(results[1].result).toEqual({ request_id: "req-retry", outcome: "focused" });
  expect(results[1].seq as number).toBeGreaterThan(results[0].seq as number);
  expect(tui.focusCalls).toEqual(["b"]);
  dispose();
});

test("V2 falls back to the selected root session when ui.tabs is unavailable", async () => {
  grantTabBinding = true;
  const plugin = await loadPlugin();
  const tui = v2Api();
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await waitFor(() => tabReports().length > 0);
  const params = tabReportParams(tabReports().at(-1));
  expect(params.active_session_id).toBe("a");
  expect(params.tabs).toEqual([{ session_id: "a", title: "", state: "idle" }]);
  dispose();
});

test("V2 sends an empty tabs snapshot when the plugin is disposed", async () => {
  grantTabBinding = true;
  const plugin = await loadPlugin();
  const tui = v2TabsApi();
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await waitFor(() => tabReports().length > 0);
  expect(tabReportParams(tabReports().at(-1)).tabs).toHaveLength(2);

  dispose();
  await waitFor(() => tabReports().some((report) => {
    const params = tabReportParams(report);
    return Array.isArray(params.tabs) && params.tabs.length === 0;
  }));
  const cleared = tabReportParams(tabReports().at(-1));
  expect(cleared.tabs).toEqual([]);
  expect(cleared.active_session_id).toBeNull();
  expect(cleared.binding_id).toBe("test-binding");
  expect(cleared.pane_id).toBe("test:p1");
});

test("V2 resends a fresh full snapshot after the subscription reconnects", async () => {
  grantTabBinding = true;
  const plugin = await loadPlugin();
  const tui = v2TabsApi();
  const dispose = await plugin.setup(tui.api);
  activeDisposers.push(dispose);
  await waitFor(() => tabReports().length > 0);
  const firstSeq = tabReportParams(tabReports().at(-1)).seq as number;
  const client = subscriptionClients.at(-1) as unknown as { emit: (event: string) => void };
  client.emit("close");
  await waitFor(() => subscriptionRequests.length >= 2 && tabReports().length > 0 &&
    (tabReportParams(tabReports().at(-1)).seq as number) > firstSeq);
  expect(tabReportParams(tabReports().at(-1)).tabs).toHaveLength(2);
  dispose();
});
