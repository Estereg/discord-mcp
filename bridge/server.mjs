#!/usr/bin/env node
import http from "node:http";
import {
  HOST,
  PORT,
  HttpError,
  getHealthSnapshot,
  isAuthorized,
  runOrca,
  sendJson,
} from "./state.mjs";
import { handleDiscordRoute } from "./routes/discord.mjs";
import { cleanupMedia, handleMediaRoute } from "./routes/media.mjs";
import { handleOrcaRoute } from "./routes/orca.mjs";
import { getPlatformCapabilities } from "./platform.mjs";

const server = http.createServer(async (req, res) => {
  req.on("error", () => {});
  res.on("error", () => {});
  try {
    const url = new URL(req.url || "/", `http://${HOST}:${PORT}`);
    const { pathname } = url;

    // Health endpoint (loopback-only, no secrets exposed)
    if (pathname === "/health" && req.method === "GET") {
      let statusText = "unknown";
      try {
        const { stdout } = await runOrca(["status"], 5000);
        statusText = stdout;
      } catch (err) {
        statusText = `error: ${err.message}`;
      }
      return sendJson(res, 200, getHealthSnapshot(statusText));
    }

    // All other routes require timing-safe Bearer token
    if (!isAuthorized(req)) {
      return sendJson(res, 401, { ok: false, error: "Unauthorized" });
    }

    if (pathname === "/platform/capabilities" && req.method === "GET") {
      const caps = await getPlatformCapabilities();
      return sendJson(res, 200, { ok: true, ...caps });
    }

    if (pathname === "/schema" && req.method === "GET") {
      return sendJson(res, 200, {
        ok: true,
        bridgeVersion: "1.0.0",
        namespaces: {
          core: ["GET /health", "GET /schema"],
          discord: [
            "GET /discord/{capabilities,state,voice-states,host-info,current-place,me,relationships,online-friends,favorite-gifs,connections,mentions,sticker-packs,soundboard-default-sounds,guilds,dms,voice/regions}",
            "GET /discord/{billing/subscriptions,premium/subscriptions,oauth2/tokens,affinities/users,affinities/guilds,settings-proto/:type}",
            "GET /discord/gifs/{search,trending}",
            "GET /discord/stickers/:id",
            "POST /discord/{rpc,outbox,inbox,events,sql,download-attachment,read-states/ack-bulk}",
            "GET /discord/{rpc,outbox,inbox,events,events/stream,sql/tables,cache/stats,cache/users,cache/drafts,cache/read-states,cache/find-message/:id}",
            "GET /discord/users/:id{,/profile}, PUT /discord/users/@me/notes/:id, PATCH /discord/users/@me/guilds/:id/settings",
            "GET/PATCH /discord/guilds/:id, GET /discord/guilds/:id/{preview,channels,roles,emojis,stickers,soundboard-sounds,bans,invites,audit-logs,regions,vanity-url,webhooks,integrations,templates,prune,welcome-screen,onboarding,widget,application-command-index,search}",
            "POST /discord/guilds/:id/{channels,roles,members-search,scheduled-events,auto-moderation/rules}, PATCH /discord/guilds/:id/{roles,members/@me,members/:uid,roles/:rid,scheduled-events/:eid,auto-moderation/rules/:rid}",
            "PUT/DELETE /discord/guilds/:id/{members/:uid/roles/:rid,bans/:uid}",
            "GET/PATCH/DELETE /discord/channels/:id, GET/POST /discord/channels/:id/{messages,invites,webhooks,threads}, POST /discord/channels/:id/{upload,voice-message,record-voice-message,typing,followers,call/ring,call/stop-ringing,send-soundboard-sound,messages/bulk-delete}",
            "GET /discord/channels/:id/{pins,search,threads/search,threads/archived/public,threads/archived/private,thread-members,application-command-index}, PUT /discord/channels/:id/voice-status",
            "GET /discord/format-messages/:id, POST /discord/forums/:id/post",
            "GET/PATCH/DELETE /discord/channels/:id/messages/:mid, POST .../{crosspost,ack,threads}, GET/PUT/DELETE .../reactions/:emoji, GET .../polls/:mid/answers/:aid, POST .../polls/:mid/expire",
            "GET/POST/PATCH/DELETE /discord/stage-instances/:id, GET/DELETE /discord/invites/:code, PATCH/DELETE /discord/webhooks/:wid",
            "POST /discord/ui/{toast,notify,copy,open-url,insert-composer,mark-read,game-activity}, GET/POST/DELETE /discord/appearance/{themes,theme,css,fonts}, POST/DELETE /discord/tweaks",
          ],
          media: [
            "GET /audio/{devices,streams,virtual-mic,phoenix-prefs}, POST /audio/{virtual-mic/create,virtual-mic/play,virtual-mic/tone,route,app-mute,app-volume,record,play}, DELETE /audio/virtual-mic",
            "GET /video/{devices,portal-camera,virtual-camera,screencast}, POST /video/{virtual-camera/start,capture-frame,screenshot,screencast/start}, DELETE /video/{virtual-camera,screencast}",
          ],
          orca: [
            "GET /agents, GET /models, GET /worktrees, GET /hosts, GET /environments, GET /search",
            "GET/POST /sessions, GET /sessions/:id{,/read}, POST /sessions/:id/{send,wait}",
            "GET /orca/{schema,status,diagnostics/memory,repos,projects,terminals,automations,orchestration/runs,orchestration/tasks,orchestration/workers,orchestration/inbox,orchestration/gates,bots,skills,skills/catalog,artifacts,references,mcp,plugins,accounts,ports,computer/capabilities,computer/windows,computer/apps}",
            "GET /orca/terminals/:id/read, POST /orca/terminals/:id/send, POST /orca/exec",
          ],
        },
      });
    }

    if (pathname.startsWith("/discord/")) {
      const handled = await handleDiscordRoute(req, res, url);
      if (handled !== false) return;
    }

    if (pathname.startsWith("/audio/") || pathname.startsWith("/video/")) {
      const handled = await handleMediaRoute(req, res, url);
      if (handled !== false) return;
    }

    const orcaHandled = await handleOrcaRoute(req, res, url);
    if (orcaHandled !== false) return;

    return sendJson(res, 404, { ok: false, error: "Not found", pathname });
  } catch (err) {
    if (err instanceof HttpError) {
      return sendJson(res, err.status, { ok: false, error: err.message });
    }
    return sendJson(res, 500, { ok: false, error: err?.message || "Internal server error" });
  }
});

let shuttingDown = false;
async function shutdown(signal) {
  if (shuttingDown) return;
  shuttingDown = true;
  console.log(`sunbird-orca-bridge shutting down (${signal})...`);
  try {
    await cleanupMedia();
  } catch {}
  server.close(() => process.exit(0));
  setTimeout(() => process.exit(0), 2000).unref();
}

process.on("SIGTERM", () => shutdown("SIGTERM"));
process.on("SIGINT", () => shutdown("SIGINT"));

server.listen(PORT, HOST, () => {
  console.log(`sunbird-orca-bridge v1.0.0 listening on http://${HOST}:${PORT}`);
});
