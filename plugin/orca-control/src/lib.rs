use std::cell::RefCell;

use sunbird::plugin::{
   appearance,
   commands::{
      Branch,
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      Subcommand,
      declare_command,
   },
   discord,
   discord_write,
   entities::Message,
   gateway,
   host,
   http,
   storage,
   stores,
   tweaks,
   types::{Place, Platform, Snowflake},
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      MessageAction,
      add_menu_action,
      add_message_action,
      copy,
      current_place,
      insert_composer,
      notify,
      open_url,
      toast,
   },
};

const PLUGIN_VERSION: &str = "1.1.0";
const MAX_REPLY_BYTES: usize = 1800;
const MAX_EVENT_JSON_BYTES: usize = 65_536;

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "bridge_url",
      title = "Orca Bridge URL",
      description = "Local HTTP bridge URL (loopback only)",
      default = "http://127.0.0.1:7842"
   )]
   bridge_url: String,

   #[setting(
      key = "bridge_token",
      title = "Bridge Token",
      description = "Bearer token from ~/.config/sunbird-orca/bridge.token",
      default = "",
      secret
   )]
   bridge_token: String,

   #[setting(
      key = "default_agent",
      title = "Default Agent",
      description = "Default Orca agent ID (e.g. antigravity, codex, opencode)",
      default = "antigravity"
   )]
   default_agent: String,

   #[setting(
      key = "forward_events",
      title = "Forward Gateway Events",
      description = "Stream live Discord Gateway events to the local Orca bridge",
      default = true
   )]
   forward_events: bool,

   #[setting(
      key = "forward_presence",
      title = "Forward Presence Updates",
      description = "Include lightweight PRESENCE_UPDATE events in the bridge stream",
      default = true
   )]
   forward_presence: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Hook {
   Command = 1,
   Sync = 2,
   Rpc = 3,
   Event = 4,
   MsgAction = 5,
   UserMenu = 6,
   ChannelMenu = 7,
   GuildMenu = 8,
}

impl From<Hook> for u32 {
   fn from(h: Hook) -> u32 {
      h as u32
   }
}

impl TryFrom<u32> for Hook {
   type Error = ();
   fn try_from(v: u32) -> Result<Self, ()> {
      match v {
         1 => Ok(Hook::Command),
         2 => Ok(Hook::Sync),
         3 => Ok(Hook::Rpc),
         4 => Ok(Hook::Event),
         5 => Ok(Hook::MsgAction),
         6 => Ok(Hook::UserMenu),
         7 => Ok(Hook::ChannelMenu),
         8 => Ok(Hook::GuildMenu),
         _ => Err(()),
      }
   }
}

struct OrcaControl;

struct Held {
   _cmd: Option<Command>,
   _subs: Vec<gateway::Subscription>,
   _actions: Vec<Action>,
   looks: Vec<appearance::Look>,
   tweaks: Vec<(String, tweaks::Held)>,
}

thread_local! {
   static ACTIVE_SESSION: RefCell<Option<String>> = const { RefCell::new(None) };
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

fn opt_text(name: &str, description: &str, required: bool) -> CommandOption {
   CommandOption {
      name: name.into(),
      description: description.into(),
      kind: OptionKind::Text,
      required,
      choices: vec![],
      min_value: None,
      max_value: None,
      min_length: None,
      max_length: None,
      channel_types: vec![],
      autocomplete: false,
   }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
   if s.len() <= max_bytes {
      return s;
   }
   let mut end = max_bytes;
   while end > 0 && !s.is_char_boundary(end) {
      end -= 1;
   }
   &s[..end]
}

fn format_code_reply(title: &str, lang: &str, body: &str) -> Outcome {
   let trimmed = truncate_utf8(body, MAX_REPLY_BYTES);
   let suffix = if body.len() > trimmed.len() { "\n…(truncated)" } else { "" };
   Outcome::Reply(format!("**{title}**\n```{lang}\n{trimmed}{suffix}\n```"))
}

fn url_encode(input: &str) -> String {
   let mut out = String::with_capacity(input.len() * 3 / 2);
   for b in input.bytes() {
      match b {
         b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
         b' ' => out.push_str("%20"),
         _ => out.push_str(&format!("%{b:02X}")),
      }
   }
   out
}

fn encode_base64(input: &[u8]) -> String {
   const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
   let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
   for chunk in input.chunks(3) {
      let b0 = chunk[0] as u32;
      let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
      let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
      let n = (b0 << 16) | (b1 << 8) | b2;
      out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
      out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
      if chunk.len() > 1 {
         out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
      } else {
         out.push('=');
      }
      if chunk.len() > 2 {
         out.push(TABLE[(n & 0x3f) as usize] as char);
      } else {
         out.push('=');
      }
   }
   out
}

fn simple_choice(label: &str) -> Choice {
   Choice {
      label: label.to_owned(),
      icon: None,
      danger: false,
   }
}

fn load_active_session() -> Option<String> {
   let raw = storage::get("active_session")?;
   serde_json::from_str::<String>(&raw).ok().or_else(|| {
      let trimmed = raw.trim().to_owned();
      if trimmed.is_empty() { None } else { Some(trimmed) }
   })
}

fn save_active_session(id: &str) {
   if let Ok(json) = serde_json::to_string(id) {
      let _ = storage::set("active_session", &json);
   }
   ACTIVE_SESSION.with(|s| *s.borrow_mut() = Some(id.to_owned()));
}

fn is_full_json_event(name: &str) -> bool {
   !matches!(name, "PRESENCE_UPDATE" | "SESSIONS_REPLACE")
}

#[sunbird_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [http, discord_read, discord_write, gateway],
   description: "Bidirectional Discord Phoenix <-> Orca AI control center with Gateway streaming, SQL cache, and native UI",
   version: "1.1.0",
   author: "estereg",
   enabled: true,
)]
impl Plugin for OrcaControl {
   async fn init() -> Result<(), String> {
      if let Some(saved) = load_active_session() {
         ACTIVE_SESSION.with(|s| *s.borrow_mut() = Some(saved));
      }

      let cmd = declare_command(
         Hook::Command.into(),
         "orca",
         "Control local Orca AI agents, bridge, and media",
         None,
         &CommandShape::Subcommands(vec![
            Branch::Subcommand(Subcommand {
               name: "status".into(),
               description: "Check Orca runtime, bridge, and plugin health".into(),
               options: vec![],
            }),
            Branch::Subcommand(Subcommand {
               name: "agents".into(),
               description: "List installed Orca agents".into(),
               options: vec![],
            }),
            Branch::Subcommand(Subcommand {
               name: "models".into(),
               description: "List available models for an agent".into(),
               options: vec![opt_text("agent", "Agent ID (optional)", false)],
            }),
            Branch::Subcommand(Subcommand {
               name: "worktrees".into(),
               description: "List Orca worktrees".into(),
               options: vec![],
            }),
            Branch::Subcommand(Subcommand {
               name: "repos".into(),
               description: "List Orca repositories".into(),
               options: vec![],
            }),
            Branch::Subcommand(Subcommand {
               name: "projects".into(),
               description: "List Orca projects".into(),
               options: vec![],
            }),
            Branch::Subcommand(Subcommand {
               name: "sessions".into(),
               description: "List active and recent Orca sessions".into(),
               options: vec![],
            }),
            Branch::Subcommand(Subcommand {
               name: "session".into(),
               description: "Set active Orca session ID".into(),
               options: vec![opt_text("id", "Orca session ID", true)],
            }),
            Branch::Subcommand(Subcommand {
               name: "show".into(),
               description: "Show details of an Orca session".into(),
               options: vec![opt_text("id", "Session ID (optional)", false)],
            }),
            Branch::Subcommand(Subcommand {
               name: "ask".into(),
               description: "Send a prompt to Orca".into(),
               options: vec![
                  opt_text("prompt", "Prompt to send to Orca", true),
                  opt_text("agent", "Agent to use (optional)", false),
               ],
            }),
            Branch::Subcommand(Subcommand {
               name: "read".into(),
               description: "Read latest output from an Orca session".into(),
               options: vec![opt_text("id", "Session ID (optional)", false)],
            }),
            Branch::Subcommand(Subcommand {
               name: "search".into(),
               description: "Search across all Orca agent sessions".into(),
               options: vec![opt_text("query", "Search query", true)],
            }),
            Branch::Subcommand(Subcommand {
               name: "terminals".into(),
               description: "List Orca managed terminals".into(),
               options: vec![],
            }),
            Branch::Subcommand(Subcommand {
               name: "runs".into(),
               description: "List Orca orchestration runs".into(),
               options: vec![],
            }),
            Branch::Subcommand(Subcommand {
               name: "tasks".into(),
               description: "List Orca orchestration tasks".into(),
               options: vec![],
            }),
            Branch::Subcommand(Subcommand {
               name: "automations".into(),
               description: "List Orca automations".into(),
               options: vec![],
            }),
            Branch::Subcommand(Subcommand {
               name: "hosts".into(),
               description: "List Orca hosts and remote environments".into(),
               options: vec![],
            }),
            Branch::Subcommand(Subcommand {
               name: "media".into(),
               description: "Control virtual camera, mic, or screenshot".into(),
               options: vec![opt_text(
                  "action",
                  "cam-start|cam-stop|cam-status|mic-start|mic-stop|screenshot",
                  true,
               )],
            }),
            Branch::Subcommand(Subcommand {
               name: "here".into(),
               description: "Send current Discord channel context to Orca".into(),
               options: vec![opt_text("prompt", "Optional instruction", false)],
            }),
            Branch::Subcommand(Subcommand {
               name: "sync".into(),
               description: "Flush queued Orca -> Discord messages".into(),
               options: vec![],
            }),
         ]),
      )
      .ok();

      let mut subs = Vec::new();
      let filter = gateway::Filter {
         channel: None,
         guild: None,
         author: None,
      };
      for ev in [
         "MESSAGE_CREATE",
         "MESSAGE_UPDATE",
         "MESSAGE_DELETE",
         "MESSAGE_DELETE_BULK",
         "MESSAGE_REACTION_ADD",
         "MESSAGE_REACTION_REMOVE",
         "MESSAGE_REACTION_REMOVE_ALL",
         "MESSAGE_REACTION_REMOVE_EMOJI",
         "MESSAGE_POLL_VOTE_ADD",
         "MESSAGE_POLL_VOTE_REMOVE",
         "VOICE_STATE_UPDATE",
         "VOICE_SERVER_UPDATE",
         "VOICE_CHANNEL_STATUS_UPDATE",
         "CALL_CREATE",
         "CALL_UPDATE",
         "CALL_DELETE",
         "STAGE_INSTANCE_CREATE",
         "STAGE_INSTANCE_UPDATE",
         "STAGE_INSTANCE_DELETE",
         "CHANNEL_CREATE",
         "CHANNEL_UPDATE",
         "CHANNEL_DELETE",
         "CHANNEL_PINS_UPDATE",
         "THREAD_CREATE",
         "THREAD_UPDATE",
         "THREAD_DELETE",
         "THREAD_LIST_SYNC",
         "GUILD_CREATE",
         "GUILD_UPDATE",
         "GUILD_DELETE",
         "GUILD_MEMBER_ADD",
         "GUILD_MEMBER_UPDATE",
         "GUILD_MEMBER_REMOVE",
         "GUILD_ROLE_CREATE",
         "GUILD_ROLE_UPDATE",
         "GUILD_ROLE_DELETE",
         "GUILD_BAN_ADD",
         "GUILD_BAN_REMOVE",
         "GUILD_EMOJIS_UPDATE",
         "GUILD_STICKERS_UPDATE",
         "GUILD_SOUNDBOARD_SOUNDS_UPDATE",
         "GUILD_SCHEDULED_EVENT_CREATE",
         "GUILD_SCHEDULED_EVENT_UPDATE",
         "GUILD_SCHEDULED_EVENT_DELETE",
         "RELATIONSHIP_ADD",
         "RELATIONSHIP_REMOVE",
         "TYPING_START",
         "PRESENCE_UPDATE",
         "USER_UPDATE",
         "USER_NOTE_UPDATE",
         "USER_SETTINGS_PROTO_UPDATE",
         "MESSAGE_ACK",
      ] {
         if let Ok(sub) = gateway::subscribe(Hook::Event.into(), ev.into(), filter.clone()) {
            subs.push(sub);
         }
      }

      let mut actions = Vec::new();
      let msg_action = MessageAction {
         row: simple_choice("Orca"),
         priority: 0,
         conditional: false,
         children: vec![
            simple_choice("Send to Orca Inbox"),
            simple_choice("Ask Active Orca Agent"),
            simple_choice("Copy Message JSON"),
         ],
      };
      if let Ok(a) = add_message_action(Hook::MsgAction.into(), &msg_action) {
         actions.push(a);
      }

      for (hook, target, label) in [
         (Hook::UserMenu, MenuTarget::User, "Orca: Send User to Inbox"),
         (Hook::ChannelMenu, MenuTarget::Channel, "Orca: Send Channel to Inbox"),
         (Hook::GuildMenu, MenuTarget::Guild, "Orca: Send Server to Inbox"),
      ] {
         let ma = MenuAction {
            row: simple_choice(label),
            priority: 0,
            conditional: false,
            children: vec![],
         };
         if let Ok(a) = add_menu_action(hook.into(), target, &ma) {
            actions.push(a);
         }
      }

      HELD.with(|h| {
         *h.borrow_mut() = Some(Held {
            _cmd: cmd,
            _subs: subs,
            _actions: actions,
            looks: Vec::new(),
            tweaks: Vec::new(),
         });
      });

      host::defer(Hook::Sync.into(), 0);
      host::defer(Hook::Rpc.into(), 0);

      Ok(())
   }

   async fn invoked(_tag: Hook, inv: Invocation, place: Place) -> Outcome {
      handle_command(inv, place).await
   }

   async fn deferred(tag: Hook, _id: Snowflake) {
      match tag {
         Hook::Sync => {
            if sync_outbox_path("/discord/outbox?wait=8000").await.is_err() {
               host::sleep(1000).await;
            }
            host::defer(Hook::Sync.into(), 0);
         },
         Hook::Rpc => {
            if process_rpc_queue().await.is_err() {
               host::sleep(1000).await;
            }
            host::defer(Hook::Rpc.into(), 0);
         },
         _ => {},
      }
   }

   async fn gateway_event(_tag: Hook, payload: &gateway::Payload) {
      let opts = Options::load();
      if !opts.forward_events {
         return;
      }
      let name = payload.event();
      if name == "PRESENCE_UPDATE" && !opts.forward_presence {
         return;
      }

      let raw_data = if is_full_json_event(&name) {
         let text = payload.json().to_text();
         if text.len() <= MAX_EVENT_JSON_BYTES {
            serde_json::from_str::<serde_json::Value>(&text).ok()
         } else {
            None
         }
      } else {
         let j = payload.json();
         let status = j.get("status").and_then(|v| v.text());
         Some(serde_json::json!({ "status": status }))
      };

      let ev = serde_json::json!({
         "event": name,
         "id": payload.id().map(|s| s.to_string()),
         "channel": payload.channel().map(|s| s.to_string()),
         "guild": payload.guild().map(|s| s.to_string()),
         "author": payload.author().map(|s| s.to_string()),
         "content": payload.content(),
         "data": raw_data,
      });
      let _ = bridge_request(http::Method::Post, "/discord/events", Some(&ev.to_string())).await;
   }

   async fn message_action(_tag: Hook, child: Option<u32>, message: &Message) {
      let id = message.id().map(|s| s.to_string());
      let channel = message.channel().map(|s| s.to_string());
      let guild = message.guild().map(|s| s.to_string());
      let author = message.author().and_then(|u| u.id().map(|s| s.to_string()));
      let content = message.content().unwrap_or_default();
      let payload = serde_json::json!({
         "kind": "message",
         "id": id,
         "channel_id": channel,
         "guild_id": guild,
         "author_id": author,
         "content": content,
      });

      match child {
         Some(2) => {
            if let Ok(pretty) = serde_json::to_string_pretty(&payload) {
               copy(&pretty);
               toast("Copied message JSON");
            }
         },
         Some(1) => {
            let prompt = format!(
               "Discord message (guild={:?}, channel={:?}, id={:?}, author={:?}):\n{}",
               guild, channel, id, author, content
            );
            let active = ACTIVE_SESSION.with(|s| s.borrow().clone());
            let opts = Options::load();
            let req = serde_json::json!({ "prompt": prompt, "agent": opts.default_agent });
            let res = match active {
               Some(sid) => bridge_request(http::Method::Post, &format!("/sessions/{sid}/send"), Some(&req.to_string())).await,
               None => bridge_request(http::Method::Post, "/discord/inbox", Some(&payload.to_string())).await,
            };
            match res {
               Ok(_) => toast("Sent message to Orca"),
               Err(e) => toast(truncate_utf8(&format!("Orca error: {e}"), 120)),
            }
         },
         _ => match bridge_request(http::Method::Post, "/discord/inbox", Some(&payload.to_string())).await {
            Ok(_) => toast("Saved message to Orca inbox"),
            Err(e) => toast(truncate_utf8(&format!("Orca error: {e}"), 120)),
         },
      }
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, target: MenuTarget, id: Snowflake) {
      let kind = match target {
         MenuTarget::User => "user",
         MenuTarget::Channel => "channel",
         MenuTarget::Guild => "guild",
      };
      let payload = serde_json::json!({ "kind": kind, "id": id.to_string() });
      match bridge_request(http::Method::Post, "/discord/inbox", Some(&payload.to_string())).await {
         Ok(_) => toast(&format!("Sent {kind} {id} to Orca inbox")),
         Err(e) => toast(truncate_utf8(&format!("Orca error: {e}"), 120)),
      }
   }

   async fn account_switched(user: Snowflake) {
      let ev = serde_json::json!({
         "event": "SUNBIRD_ACCOUNT_SWITCHED",
         "author": user.to_string(),
         "data": { "user_id": user.to_string() },
      });
      let _ = bridge_request(http::Method::Post, "/discord/events", Some(&ev.to_string())).await;
   }
}

async fn bridge_request(method: http::Method, path: &str, body: Option<&str>) -> Result<String, String> {
   let opts = Options::load();
   let base = opts.bridge_url.trim_end_matches('/');
   if !(base.starts_with("http://127.0.0.1") || base.starts_with("http://localhost")) {
      return Err("Bridge URL must be loopback (127.0.0.1 or localhost)".into());
   }
   let url = format!("{base}{path}");
   let mut headers = vec![
      ("Accept".into(), "application/json".into()),
      ("X-Plugin-Version".into(), PLUGIN_VERSION.into()),
   ];
   if !opts.bridge_token.is_empty() {
      headers.push(("Authorization".into(), format!("Bearer {}", opts.bridge_token)));
   }
   if body.is_some() {
      headers.push(("Content-Type".into(), "application/json".into()));
   }
   let req = http::Request {
      method,
      url,
      headers,
      body: body.map(|b| b.as_bytes().to_vec()),
   };
   let resp = http::fetch(req).await.map_err(|e| format!("HTTP error: {e:?}"))?;
   let text = String::from_utf8_lossy(&resp.body).into_owned();
   if resp.status >= 400 {
      return Err(format!("Bridge HTTP {}: {}", resp.status, truncate_utf8(&text, 300)));
   }
   Ok(text)
}

fn get_opt_str(inv: &Invocation, name: &str) -> Option<String> {
   inv.arguments
      .iter()
      .find(|o| o.name == name)
      .and_then(|o| match &o.value {
         OptionValue::Text(s) => Some(s.clone()),
         _ => None,
      })
}

async fn handle_command(inv: Invocation, place: Place) -> Outcome {
   let sub = inv.path.first().map(|s| s.as_str()).unwrap_or("status");
   match sub {
      "status" => match bridge_request(http::Method::Get, "/health", None).await {
         Ok(res) => format_code_reply(&format!("Orca Bridge (plugin v{PLUGIN_VERSION})"), "json", &res),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      "agents" => match bridge_request(http::Method::Get, "/agents", None).await {
         Ok(res) => format_code_reply("Orca Agents", "json", &res),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      "models" => {
         let path = match get_opt_str(&inv, "agent") {
            Some(a) => format!("/models?agent={}", url_encode(&a)),
            None => "/models".into(),
         };
         match bridge_request(http::Method::Get, &path, None).await {
            Ok(res) => format_code_reply("Orca Models", "", &res),
            Err(e) => Outcome::Reply(format!("**Error:** {e}")),
         }
      },
      "worktrees" => match bridge_request(http::Method::Get, "/worktrees", None).await {
         Ok(res) => format_code_reply("Orca Worktrees", "", &res),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      "repos" => match bridge_request(http::Method::Get, "/orca/repos", None).await {
         Ok(res) => format_code_reply("Orca Repos", "", &res),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      "projects" => match bridge_request(http::Method::Get, "/orca/projects", None).await {
         Ok(res) => format_code_reply("Orca Projects", "", &res),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      "sessions" => match bridge_request(http::Method::Get, "/sessions", None).await {
         Ok(res) => format_code_reply("Orca Sessions", "", &res),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      "session" => match get_opt_str(&inv, "id") {
         Some(id) => {
            save_active_session(&id);
            Outcome::Reply(format!("Active Orca session set to `{id}`"))
         },
         None => Outcome::Reply("**Error:** Missing session id".into()),
      },
      "show" => {
         let target_id = get_opt_str(&inv, "id").or_else(|| ACTIVE_SESSION.with(|s| s.borrow().clone()));
         match target_id {
            Some(id) => match bridge_request(http::Method::Get, &format!("/sessions/{}", url_encode(&id)), None).await {
               Ok(res) => format_code_reply(&format!("Orca Session `{id}`"), "", &res),
               Err(e) => Outcome::Reply(format!("**Error:** {e}")),
            },
            None => Outcome::Reply("**Error:** No active session. Use `/orca session <id>` first.".into()),
         }
      },
      "ask" => {
         let prompt = match get_opt_str(&inv, "prompt") {
            Some(p) => p,
            None => return Outcome::Reply("**Error:** Missing prompt".into()),
         };
         let opts = Options::load();
         let agent = get_opt_str(&inv, "agent").unwrap_or(opts.default_agent);
         let active = ACTIVE_SESSION.with(|s| s.borrow().clone());
         let payload = serde_json::json!({ "prompt": prompt, "agent": agent }).to_string();
         let res = match active {
            Some(ref id) => {
               bridge_request(http::Method::Post, &format!("/sessions/{}/send", url_encode(id)), Some(&payload)).await
            },
            None => bridge_request(http::Method::Post, "/sessions", Some(&payload)).await,
         };
         match res {
            Ok(out) => format_code_reply(&format!("Orca ({agent})"), "", &out),
            Err(e) => Outcome::Reply(format!("**Error:** {e}")),
         }
      },
      "read" => {
         let id = get_opt_str(&inv, "id").or_else(|| ACTIVE_SESSION.with(|s| s.borrow().clone()));
         match id {
            Some(sid) => match bridge_request(http::Method::Get, &format!("/sessions/{}/read", url_encode(&sid)), None).await {
               Ok(out) => format_code_reply(&format!("Session `{sid}`"), "", &out),
               Err(e) => Outcome::Reply(format!("**Error:** {e}")),
            },
            None => Outcome::Reply("**Error:** No active session. Use `/orca session <id>` first.".into()),
         }
      },
      "search" => {
         let query = match get_opt_str(&inv, "query") {
            Some(q) => q,
            None => return Outcome::Reply("**Error:** Missing query".into()),
         };
         let path = format!("/search?q={}", url_encode(&query));
         match bridge_request(http::Method::Get, &path, None).await {
            Ok(res) => format_code_reply("Orca Search", "", &res),
            Err(e) => Outcome::Reply(format!("**Error:** {e}")),
         }
      },
      "terminals" => match bridge_request(http::Method::Get, "/orca/terminals", None).await {
         Ok(res) => format_code_reply("Orca Terminals", "", &res),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      "runs" => match bridge_request(http::Method::Get, "/orca/orchestration/runs", None).await {
         Ok(res) => format_code_reply("Orca Runs", "", &res),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      "tasks" => match bridge_request(http::Method::Get, "/orca/orchestration/tasks", None).await {
         Ok(res) => format_code_reply("Orca Tasks", "", &res),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      "automations" => match bridge_request(http::Method::Get, "/orca/automations", None).await {
         Ok(res) => format_code_reply("Orca Automations", "", &res),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      "hosts" => match bridge_request(http::Method::Get, "/hosts", None).await {
         Ok(res) => format_code_reply("Orca Hosts", "", &res),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      "media" => {
         let action = get_opt_str(&inv, "action").unwrap_or_default();
         let res = match action.as_str() {
            "cam-start" => bridge_request(http::Method::Post, "/video/virtual-camera/start", Some("{}")).await,
            "cam-stop" => bridge_request(http::Method::Delete, "/video/virtual-camera", None).await,
            "cam-status" => bridge_request(http::Method::Get, "/video/virtual-camera", None).await,
            "mic-start" => bridge_request(http::Method::Post, "/audio/virtual-mic/create", Some("{}")).await,
            "mic-stop" => bridge_request(http::Method::Delete, "/audio/virtual-mic", None).await,
            "screenshot" => bridge_request(http::Method::Post, "/video/screenshot", Some(r#"{"mode":"fullscreen"}"#)).await,
            _ => return Outcome::Reply("Actions: `cam-start`, `cam-stop`, `cam-status`, `mic-start`, `mic-stop`, `screenshot`".into()),
         };
         match res {
            Ok(out) => format_code_reply(&format!("Media ({action})"), "json", &out),
            Err(e) => Outcome::Reply(format!("**Error:** {e}")),
         }
      },
      "here" => {
         let prompt = get_opt_str(&inv, "prompt").unwrap_or_default();
         let payload = serde_json::json!({
            "kind": "place",
            "guild_id": place.guild.map(|g| g.to_string()),
            "channel_id": place.channel.map(|c| c.to_string()),
            "prompt": prompt,
         });
         match bridge_request(http::Method::Post, "/discord/inbox", Some(&payload.to_string())).await {
            Ok(_) => Outcome::Reply("Sent current channel context to Orca inbox.".into()),
            Err(e) => Outcome::Reply(format!("**Error:** {e}")),
         }
      },
      "sync" => match sync_outbox_path("/discord/outbox").await {
         Ok(msg) => Outcome::Reply(msg),
         Err(e) => Outcome::Reply(format!("**Error:** {e}")),
      },
      _ => Outcome::Reply(format!("**Error:** Unknown subcommand: {sub}")),
   }
}

async fn resolve_dm_channel(recipient: &str) -> Result<String, String> {
   if recipient.chars().all(|c| c.is_ascii_digit()) && recipient.len() >= 15 {
      // Open/get DM with user ID
      let body = serde_json::json!({ "recipient_id": recipient }).to_string();
      let dm_resp = discord_write::send(discord_write::Write {
         method: discord_write::WriteMethod::Post,
         path: "/users/@me/channels".into(),
         body: Some(body),
      })
      .await
      .map_err(|e| format!("DM open error: {e:?}"))?;
      let v: serde_json::Value = serde_json::from_str(&dm_resp.body).map_err(|e| e.to_string())?;
      if let Some(cid) = v.get("id").and_then(|x| x.as_str()) {
         return Ok(cid.to_owned());
      }
      return Err(format!("Could not open DM for user {recipient}"));
   }

   let needle = recipient.to_lowercase();
   if let Ok(rel_resp) = discord::get("/users/@me/relationships".into()).await {
      if let Ok(serde_json::Value::Array(list)) = serde_json::from_str(&rel_resp.body) {
         if let Some(uid) = list.iter().find_map(|r| {
            let user = r.get("user")?;
            let matches = [
               user.get("username").and_then(|v| v.as_str()),
               user.get("global_name").and_then(|v| v.as_str()),
               r.get("nickname").and_then(|v| v.as_str()),
            ]
            .into_iter()
            .flatten()
            .any(|s| s.to_lowercase() == needle || s.to_lowercase().contains(&needle));
            if matches {
               user.get("id").and_then(|v| v.as_str()).map(String::from)
            } else {
               None
            }
         }) {
            return Box::pin(resolve_dm_channel(&uid)).await;
         }
      }
   }

   if let Ok(dm_list_resp) = discord::get("/users/@me/channels".into()).await {
      if let Ok(serde_json::Value::Array(channels)) = serde_json::from_str(&dm_list_resp.body) {
         if let Some(cid) = channels.iter().find_map(|c| {
            let recips = c.get("recipients")?.as_array()?;
            let ok = recips.iter().any(|u| {
               [
                  u.get("username").and_then(|v| v.as_str()),
                  u.get("global_name").and_then(|v| v.as_str()),
               ]
               .into_iter()
               .flatten()
               .any(|s| s.to_lowercase() == needle || s.to_lowercase().contains(&needle))
            });
            if ok {
               c.get("id").and_then(|v| v.as_str()).map(String::from)
            } else {
               None
            }
         }) {
            return Ok(cid);
         }
      }
   }

   Err(format!("Recipient not found: {recipient}"))
}

async fn sync_outbox_path(path: &str) -> Result<String, String> {
   let raw = bridge_request(http::Method::Get, path, None).await?;
   let val: serde_json::Value = serde_json::from_str(&raw).map_err(|e| format!("JSON error: {e}"))?;
   let items = val.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
   if items.is_empty() {
      return Ok("No queued Orca -> Discord messages.".into());
   }

   let mut sent = 0usize;
   for item in items {
      let content = item.get("content").and_then(|v| v.as_str()).unwrap_or("");
      if content.is_empty() {
         continue;
      }
      let channel_id = if let Some(cid) = item.get("channel_id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
         Ok(cid.to_owned())
      } else {
         let recipient = item.get("recipient").and_then(|v| v.as_str()).unwrap_or("");
         if recipient.is_empty() {
            continue;
         }
         resolve_dm_channel(recipient).await
      };

      if let Ok(cid) = channel_id {
         let payload = serde_json::json!({ "content": content }).to_string();
         if discord_write::send(discord_write::Write {
            method: discord_write::WriteMethod::Post,
            path: format!("/channels/{cid}/messages"),
            body: Some(payload),
         })
         .await
         .is_ok()
         {
            sent += 1;
         }
      }
   }
   Ok(format!("Sent {sent} queued message(s) to Discord."))
}

fn platform_name(p: Platform) -> &'static str {
   match p {
      Platform::Android => "android",
      Platform::Ios => "ios",
      Platform::Windows => "windows",
      Platform::Linux => "linux",
      Platform::Macos => "macos",
   }
}

async fn execute_rpc(item: &serde_json::Value) -> serde_json::Value {
   let method = item.get("method").and_then(|v| v.as_str()).unwrap_or("GET").to_uppercase();
   let path = item.get("path").and_then(|v| v.as_str()).unwrap_or("");

   match method.as_str() {
      "HOST_INFO" => {
         let now = host::now();
         let place = current_place();
         serde_json::json!({
            "ok": true,
            "plugin_version": PLUGIN_VERSION,
            "sunbird_version": host::sunbird_version(),
            "platform": platform_name(host::running_on()),
            "current_user": host::current_user().map(|u| u.to_string()),
            "local_offset": host::local_offset(now),
            "current_place": {
               "guild": place.guild.map(|g| g.to_string()),
               "channel": place.channel.map(|c| c.to_string()),
            }
         })
      },
      "CURRENT_PLACE" => {
         let place = current_place();
         serde_json::json!({
            "ok": true,
            "guild": place.guild.map(|g| g.to_string()),
            "channel": place.channel.map(|c| c.to_string()),
         })
      },
      "TOAST" => {
         let text = item.get("body").and_then(|b| b.as_str()).unwrap_or(path);
         toast(text);
         serde_json::json!({ "ok": true })
      },
      "NOTIFY" => {
         let title = item.get("body").and_then(|b| b.get("title")).and_then(|v| v.as_str()).unwrap_or("Orca");
         let body = item.get("body").and_then(|b| b.get("body")).and_then(|v| v.as_str()).map(String::from);
         let sticky = item.get("body").and_then(|b| b.get("sticky")).and_then(|v| v.as_bool()).unwrap_or(false);
         notify(title, body.as_deref(), sticky);
         serde_json::json!({ "ok": true })
      },
      "CLIPBOARD_COPY" => {
         let text = item.get("body").and_then(|b| b.as_str()).unwrap_or(path);
         copy(text);
         serde_json::json!({ "ok": true })
      },
      "OPEN_URL" => {
         let url = item.get("body").and_then(|b| b.as_str()).unwrap_or(path);
         match open_url(url) {
            Ok(()) => serde_json::json!({ "ok": true }),
            Err(e) => serde_json::json!({ "ok": false, "error": e.name() }),
         }
      },
      "INSERT_COMPOSER" => {
         let text = item.get("body").and_then(|b| b.as_str()).unwrap_or(path);
         match insert_composer(text) {
            Ok(()) => serde_json::json!({ "ok": true }),
            Err(e) => serde_json::json!({ "ok": false, "error": e.name() }),
         }
      },
      "MARK_READ" => {
         let guilds: Vec<Snowflake> = item
            .get("body")
            .and_then(|b| b.as_array())
            .map(|arr| {
               arr.iter()
                  .filter_map(|v| v.as_str().and_then(|s| s.parse::<u64>().ok()).or_else(|| v.as_u64()))
                  .collect()
            })
            .unwrap_or_default();
         match discord_write::mark_read(guilds).await {
            Ok(()) => serde_json::json!({ "ok": true }),
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
         }
      },
      "GAME_ACTIVITY" => {
         let shown = item.get("body").and_then(|b| b.as_bool()).unwrap_or(true);
         match discord_write::set_game_activity(shown).await {
            Ok(()) => serde_json::json!({ "ok": true }),
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
         }
      },
      "THEMES" => match appearance::themes() {
         Ok(list) => {
            let themes: Vec<serde_json::Value> = list
               .into_iter()
               .map(|t| serde_json::json!({ "file": t.file, "name": t.name, "description": t.description, "author": t.author }))
               .collect();
            serde_json::json!({ "ok": true, "themes": themes })
         },
         Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
      },
      "APPLY_THEME" => {
         let file = item.get("body").and_then(|b| b.as_str()).unwrap_or(path);
         match appearance::apply_theme(file) {
            Ok(look) => {
               HELD.with(|h| {
                  if let Some(ref mut held) = *h.borrow_mut() {
                     held.looks.push(look);
                  }
               });
               serde_json::json!({ "ok": true })
            },
            Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
         }
      },
      "THEME_CSS" => {
         let css = item.get("body").and_then(|b| b.as_str()).unwrap_or(path);
         match appearance::theme_css(css) {
            Ok(look) => {
               HELD.with(|h| {
                  if let Some(ref mut held) = *h.borrow_mut() {
                     held.looks.push(look);
                  }
               });
               serde_json::json!({ "ok": true })
            },
            Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
         }
      },
      "CLEAR_THEME" => {
         HELD.with(|h| {
            if let Some(ref mut held) = *h.borrow_mut() {
               held.looks.clear();
            }
         });
         serde_json::json!({ "ok": true })
      },
      "FONTS" => match appearance::fonts() {
         Ok(fonts) => serde_json::json!({ "ok": true, "fonts": fonts }),
         Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
      },
      "SET_FONTS" => {
         let main = item.get("body").and_then(|b| b.get("main")).and_then(|v| v.as_str()).unwrap_or("");
         let mono = item.get("body").and_then(|b| b.get("mono")).and_then(|v| v.as_str()).unwrap_or("");
         match appearance::set_fonts(main, mono) {
            Ok(look) => {
               HELD.with(|h| {
                  if let Some(ref mut held) = *h.borrow_mut() {
                     held.looks.push(look);
                  }
               });
               serde_json::json!({ "ok": true })
            },
            Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
         }
      },
      "TWEAK_TAKE" => {
         let name = item.get("body").and_then(|b| b.as_str()).unwrap_or(path);
         match tweaks::take(name) {
            Ok(held_tweak) => {
               HELD.with(|h| {
                  if let Some(ref mut held) = *h.borrow_mut() {
                     held.tweaks.push((name.to_owned(), held_tweak));
                  }
               });
               serde_json::json!({ "ok": true })
            },
            Err(e) => serde_json::json!({ "ok": false, "error": e.name() }),
         }
      },
      "TWEAK_CLEAR" => {
         let name = item.get("body").and_then(|b| b.as_str());
         HELD.with(|h| {
            if let Some(ref mut held) = *h.borrow_mut() {
               match name {
                  Some(n) => held.tweaks.retain(|(k, _)| k != n),
                  None => held.tweaks.clear(),
               }
            }
         });
         serde_json::json!({ "ok": true })
      },
      "FIND_MESSAGE" => {
         let id_str = item.get("body").and_then(|b| b.as_str()).unwrap_or(path.trim_start_matches('/'));
         match id_str.parse::<u64>() {
            Ok(mid) => match stores::find_message(mid).await {
               Some(m) => serde_json::json!({
                  "ok": true,
                  "found": true,
                  "message": {
                     "id": m.id().map(|s| s.to_string()),
                     "channel_id": m.channel().map(|s| s.to_string()),
                     "guild_id": m.guild().map(|s| s.to_string()),
                     "author_id": m.author().and_then(|u| u.id().map(|s| s.to_string())),
                     "content": m.content(),
                  }
               }),
               None => serde_json::json!({ "ok": true, "found": false }),
            },
            Err(_) => serde_json::json!({ "ok": false, "error": "Invalid message snowflake" }),
         }
      },
      "SQL" => {
         if path.is_empty() {
            return serde_json::json!({ "ok": false, "error": "Missing SQL query" });
         }
         let args: Vec<String> = item
            .get("body")
            .and_then(|b| b.as_array())
            .map(|arr| {
               arr.iter()
                  .map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))
                  .collect()
            })
            .unwrap_or_default();
         match stores::sql(path.to_string(), args).await {
            Ok(rows) => {
               let mapped_rows: Vec<Vec<serde_json::Value>> = rows
                  .rows
                  .into_iter()
                  .map(|r| {
                     r.into_iter()
                        .map(|c| match c {
                           stores::Cell::Null => serde_json::Value::Null,
                           stores::Cell::Integer(i) => serde_json::json!(i),
                           stores::Cell::Real(f) => serde_json::json!(f),
                           stores::Cell::Text(s) => serde_json::json!(s),
                           stores::Cell::Blob(b) => {
                              let b64 = encode_base64(&b);
                              match std::str::from_utf8(&b) {
                                 Ok(utf8) => serde_json::json!({ "type": "blob", "bytes": b.len(), "base64": b64, "utf8": utf8 }),
                                 Err(_) => serde_json::json!({ "type": "blob", "bytes": b.len(), "base64": b64 }),
                              }
                           },
                        })
                        .collect()
                  })
                  .collect();
               serde_json::json!({ "ok": true, "columns": rows.columns, "rows": mapped_rows })
            },
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
         }
      },
      "ONLINE_FRIENDS" => serde_json::json!({ "ok": true, "online_friends": gateway::online_friends() }),
      "FAVORITE_GIFS" => match discord::favorite_gifs().await {
         Ok(gifs) => {
            let list: Vec<serde_json::Value> = gifs
               .into_iter()
               .map(|g| serde_json::json!({ "url": g.url, "src": g.src, "width": g.width, "height": g.height }))
               .collect();
            serde_json::json!({ "ok": true, "gifs": list })
         },
         Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
      },
      "GET" => {
         if path.is_empty() {
            return serde_json::json!({ "ok": false, "error": "Missing path" });
         }
         match discord::get(path.to_string()).await {
            Ok(resp) => serde_json::json!({ "ok": true, "status": resp.status, "body": resp.body }),
            Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
         }
      },
      "POST" | "PUT" | "PATCH" | "DELETE" => {
         if path.is_empty() {
            return serde_json::json!({ "ok": false, "error": "Missing path" });
         }
         let write_method = match method.as_str() {
            "POST" => discord_write::WriteMethod::Post,
            "PUT" => discord_write::WriteMethod::Put,
            "PATCH" => discord_write::WriteMethod::Patch,
            _ => discord_write::WriteMethod::Delete,
         };
         let body_str = item.get("body").and_then(|b| {
            if b.is_null() {
               None
            } else if let Some(s) = b.as_str() {
               Some(s.to_owned())
            } else {
               Some(b.to_string())
            }
         });
         match discord_write::send(discord_write::Write {
            method: write_method,
            path: path.to_string(),
            body: body_str,
         })
         .await
         {
            Ok(resp) => serde_json::json!({ "ok": true, "status": resp.status, "body": resp.body }),
            Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
         }
      },
      other => serde_json::json!({ "ok": false, "error": format!("Unsupported RPC method: {other}") }),
   }
}

async fn process_rpc_queue() -> Result<(), String> {
   let raw = bridge_request(http::Method::Get, "/discord/rpc?wait=8000", None).await?;
   let val: serde_json::Value = serde_json::from_str(&raw).map_err(|e| format!("RPC JSON: {e}"))?;
   let items = val.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();

   for item in items {
      let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
      if id.is_empty() {
         continue;
      }
      let result_payload = execute_rpc(&item).await;
      let _ = bridge_request(
         http::Method::Post,
         &format!("/discord/rpc/{}/result", url_encode(id)),
         Some(&result_payload.to_string()),
      )
      .await;
   }
   Ok(())
}
