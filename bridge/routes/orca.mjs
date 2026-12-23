import { HttpError, parseBody, runOrca, sendJson } from "../state.mjs";

// Strict allowlist of safe, non-credential Orca CLI command prefixes for POST /orca/exec
const ALLOWED_EXEC_PREFIXES = [
  ["status"],
  ["diagnostics", "memory"],
  ["agent", "installed"],
  ["agent", "models"],
  ["agent", "list"],
  ["agent", "show"],
  ["agent", "read"],
  ["agent", "send"],
  ["agent", "wait"],
  ["agent", "launch"],
  ["agent", "hooks", "status"],
  ["search"],
  ["worktree", "list"],
  ["worktree", "current"],
  ["worktree", "show"],
  ["worktree", "ps"],
  ["worktree", "activate"],
  ["worktree", "create"],
  ["repo", "list"],
  ["repo", "show"],
  ["repo", "search-refs"],
  ["project", "list"],
  ["project", "setups"],
  ["terminal", "list"],
  ["terminal", "show"],
  ["terminal", "read"],
  ["terminal", "create"],
  ["terminal", "send"],
  ["terminal", "rename"],
  ["terminal", "switch"],
  ["orchestration", "run-list"],
  ["orchestration", "run-current"],
  ["orchestration", "run-show"],
  ["orchestration", "run-create"],
  ["orchestration", "task-list"],
  ["orchestration", "task-create"],
  ["orchestration", "task-update"],
  ["orchestration", "worker-list"],
  ["orchestration", "worker-show"],
  ["orchestration", "worker-read"],
  ["orchestration", "inbox"],
  ["orchestration", "gate-list"],
  ["orchestration", "check"],
  ["automations", "list"],
  ["automations", "show"],
  ["automations", "runs"],
  ["file", "diff"],
  ["file", "open-changed"],
  ["bot", "list"],
  ["bot", "chats"],
  ["bot", "asks"],
  ["bot", "tools"],
  ["bot", "connectors"],
  ["skills", "installed"],
  ["skills", "list"],
  ["skills", "get"],
  ["artifacts", "list"],
  ["reference", "list"],
  ["reference", "find"],
  ["host", "list"],
  ["environment", "list"],
  ["environment", "show"],
  ["environment", "status"],
  ["mcp", "list"],
  ["plugin", "list"],
  ["account", "list"],
  ["ports"],
  ["speech", "openai-key", "status"],
  ["computer", "capabilities"],
  ["computer", "list-apps"],
  ["computer", "list-windows"],
  ["window", "list"],
  ["tab", "list"],
  ["tab", "current"],
];

function isAllowedOrcaArgs(args) {
  if (!Array.isArray(args) || args.length === 0 || args.length > 32) return false;
  if (!args.every((a) => typeof a === "string" && a.length <= 4096 && !a.includes("\0"))) return false;
  return ALLOWED_EXEC_PREFIXES.some(
    (prefix) => args.length >= prefix.length && prefix.every((tok, i) => args[i] === tok)
  );
}

let CACHED_SCHEMA = null;

async function simpleGet(res, args, timeoutMs = 10000) {
  const { stdout } = await runOrca(args, timeoutMs);
  return sendJson(res, 200, { ok: true, raw: stdout });
}

export async function handleOrcaRoute(req, res, url) {
  const { pathname } = url;

  // --- Legacy & top-level shortcuts ---
  if (pathname === "/agents" && req.method === "GET") {
    const { stdout } = await runOrca(["agent", "installed"], 8000);
    const agents = stdout
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => l && !l.startsWith("ID") && !l.startsWith("-"))
      .map((l) => l.split(/\s+/)[0]);
    return sendJson(res, 200, { ok: true, agents, raw: stdout });
  }

  if (pathname === "/models" && req.method === "GET") {
    const agent = url.searchParams.get("agent");
    const args = ["agent", "models"];
    if (agent) args.push("--agent", agent);
    return simpleGet(res, args, 10000);
  }

  if (pathname === "/worktrees" && req.method === "GET") return simpleGet(res, ["worktree", "list"]);
  if (pathname === "/hosts" && req.method === "GET") return simpleGet(res, ["host", "list"]);
  if (pathname === "/environments" && req.method === "GET") return simpleGet(res, ["environment", "list"]);

  if (pathname === "/search" && req.method === "GET") {
    const q = String(url.searchParams.get("q") || "").trim();
    if (!q) throw new HttpError(400, "Missing q");
    return simpleGet(res, ["search", q], 12000);
  }

  if (pathname === "/sessions" && req.method === "GET") return simpleGet(res, ["agent", "list"]);

  if (pathname === "/sessions" && req.method === "POST") {
    const body = await parseBody(req);
    const prompt = String(body.prompt || "").trim();
    const agent = String(body.agent || "antigravity").trim();
    if (!prompt) throw new HttpError(400, "Missing prompt");
    const args = ["agent", "launch", "--agent", agent, prompt];
    if (body.model) args.splice(4, 0, "--model", String(body.model));
    const { stdout } = await runOrca(args, 20000);
    return sendJson(res, 200, { ok: true, output: stdout });
  }

  const sendMatch = pathname.match(/^\/sessions\/([^/]+)\/send$/);
  if (sendMatch && req.method === "POST") {
    const id = decodeURIComponent(sendMatch[1]);
    const body = await parseBody(req);
    const prompt = String(body.prompt || "").trim();
    if (!prompt) throw new HttpError(400, "Missing prompt");
    const { stdout } = await runOrca(["agent", "send", id, prompt], 20000);
    return sendJson(res, 200, { ok: true, output: stdout });
  }

  const readMatch = pathname.match(/^\/sessions\/([^/]+)\/read$/);
  if (readMatch && req.method === "GET") {
    const id = decodeURIComponent(readMatch[1]);
    return simpleGet(res, ["agent", "read", id], 12000);
  }

  const waitMatch = pathname.match(/^\/sessions\/([^/]+)\/wait$/);
  if (waitMatch && req.method === "POST") {
    const id = decodeURIComponent(waitMatch[1]);
    return simpleGet(res, ["agent", "wait", id], 28000);
  }

  const showMatch = pathname.match(/^\/sessions\/([^/]+)$/);
  if (showMatch && req.method === "GET") {
    const id = decodeURIComponent(showMatch[1]);
    return simpleGet(res, ["agent", "show", id], 8000);
  }

  // --- Extended /orca/* namespace ---
  if (pathname === "/orca/schema" && req.method === "GET") {
    if (!CACHED_SCHEMA) {
      const { stdout } = await runOrca(["agent-context", "--json"], 10000);
      CACHED_SCHEMA = JSON.parse(stdout);
    }
    return sendJson(res, 200, {
      ok: true,
      schemaVersion: CACHED_SCHEMA.schemaVersion,
      commandCount: CACHED_SCHEMA.commandCount,
      allowedExecPrefixes: ALLOWED_EXEC_PREFIXES.map((p) => p.join(" ")),
      commands: url.searchParams.get("full") === "1" ? CACHED_SCHEMA.commands : undefined,
    });
  }

  if (pathname === "/orca/exec" && req.method === "POST") {
    const body = await parseBody(req);
    const args = body.args;
    if (!isAllowedOrcaArgs(args)) {
      throw new HttpError(403, "Command prefix not in safe allowlist");
    }
    const timeoutMs = Math.max(1000, Math.min(Number(body.timeoutMs || 15000), 30000));
    const { stdout, stderr } = await runOrca(args, timeoutMs);
    return sendJson(res, 200, { ok: true, args, stdout, stderr });
  }

  const staticMap = {
    "/orca/status": ["status"],
    "/orca/diagnostics/memory": ["diagnostics", "memory"],
    "/orca/repos": ["repo", "list"],
    "/orca/projects": ["project", "list"],
    "/orca/terminals": ["terminal", "list"],
    "/orca/automations": ["automations", "list"],
    "/orca/orchestration/runs": ["orchestration", "run-list"],
    "/orca/orchestration/tasks": ["orchestration", "task-list"],
    "/orca/orchestration/workers": ["orchestration", "worker-list"],
    "/orca/orchestration/inbox": ["orchestration", "inbox"],
    "/orca/orchestration/gates": ["orchestration", "gate-list"],
    "/orca/bots": ["bot", "list"],
    "/orca/skills": ["skills", "installed"],
    "/orca/skills/catalog": ["skills", "list"],
    "/orca/artifacts": ["artifacts", "list"],
    "/orca/references": ["reference", "list"],
    "/orca/mcp": ["mcp", "list"],
    "/orca/plugins": ["plugin", "list"],
    "/orca/accounts": ["account", "list"],
    "/orca/ports": ["ports"],
    "/orca/computer/capabilities": ["computer", "capabilities"],
    "/orca/computer/windows": ["computer", "list-windows"],
    "/orca/computer/apps": ["computer", "list-apps"],
  };
  if (pathname === "/orca/ports" && req.method === "GET") {
    const wt = url.searchParams.get("worktree");
    const args = ["ports"];
    if (wt) args.push("--worktree", wt);
    try {
      return await simpleGet(res, args, 10000);
    } catch (err) {
      return sendJson(res, 200, { ok: true, raw: "", note: (err.stderr || err.message || "").trim() });
    }
  }
  if (req.method === "GET" && staticMap[pathname]) {
    const baseArgs = [...staticMap[pathname]];
    const runId = url.searchParams.get("run");
    const fromHandle = url.searchParams.get("from");
    const wt = url.searchParams.get("worktree");
    if (runId && pathname.startsWith("/orca/orchestration/")) baseArgs.push("--run", runId);
    if (fromHandle && pathname.startsWith("/orca/orchestration/")) baseArgs.push("--from", fromHandle);
    if (wt && pathname === "/orca/references") baseArgs.push("--worktree", wt);
    try {
      return await simpleGet(res, baseArgs, 12000);
    } catch (err) {
      const msg = (err.stderr || err.stdout || err.message || "").trim();
      if (/run_required|No Run is bound|Missing required --worktree|no_active_sender_terminal|Could not determine the calling terminal|No Orca workspace/i.test(msg)) {
        return sendJson(res, 200, { ok: true, raw: "", note: msg });
      }
      throw err;
    }
  }

  const termReadMatch = pathname.match(/^\/orca\/terminals\/([^/]+)\/read$/);
  if (termReadMatch && req.method === "GET") {
    return simpleGet(res, ["terminal", "read", decodeURIComponent(termReadMatch[1])], 10000);
  }

  const termSendMatch = pathname.match(/^\/orca\/terminals\/([^/]+)\/send$/);
  if (termSendMatch && req.method === "POST") {
    const body = await parseBody(req);
    const input = String(body.input || "");
    if (!input) throw new HttpError(400, "Missing input");
    return simpleGet(res, ["terminal", "send", decodeURIComponent(termSendMatch[1]), input], 10000);
  }

  return false;
}
