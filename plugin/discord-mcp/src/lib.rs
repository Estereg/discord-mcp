use std::cell::RefCell;

mod i18n;
mod i18n_extra;
mod languages;
mod util;
use languages::{
   DEFAULT_LANG_CODE,
   Language,
   build_channel_digest_prompt,
   build_chat_assistant_prompt,
   build_explain_prompt,
   build_summary_prompt,
   build_translate_prompt,
   filter_languages,
   find_by_code,
};
use util::{
   MediaItem,
   ProposedAction,
   canonical_media_key,
   collect_mention_ids,
   encode_base64,
   expand_media_tokens,
   extract_links,
   extract_media_tokens,
   format_compact_ascii_table,
   friendly_link_label,
   is_channel_blocked,
   is_discord_media_url,
   is_gif_url,
   is_loopback_url,
   is_table_separator_line,
   media_preview_spec,
   parse_assistant_directives,
   parse_markdown_table,
   resolve_discord_syntax,
   sanitize_report_text,
   split_report_sections,
   strip_gif_urls,
   strip_inline_markdown,
   truncate_utf8,
   url_encode,
   url_path_ext,
};

use sunbird::plugin::{
   appearance,
   discord,
   discord_write,
   entities::Message,
   gateway,
   host,
   http,
   settings,
   storage,
   stores,
   tweaks,
   types::{Icon, Place, Platform, Snowflake},
   ui::{
      Action,
      Align,
      Badge,
      Button,
      ButtonStyle,
      Choice,
      Component,
      Decorator,
      Dialog,
      DialogSize,
      FloatingPanel,
      Frames,
      Glyph,
      GlyphArt,
      Image,
      Input,
      InputStyle,
      MenuAction,
      MenuTarget,
      MessageAction,
      Mounted,
      Node,
      Panel,
      PanelButton,
      PanelHeight,
      PanelProgress,
      PanelWidth,
      Piece,
      Progress,
      Rendered,
      Scroll,
      Select,
      SelectEntry,
      Shortcut,
      Space,
      Stack,
      Text,
      TextStyle,
      UserPanel,
      add_menu_action,
      add_message_action,
      add_message_button,
      add_shortcut,
      add_user_panel,
      choose,
      copy,
      current_place,
      decorate,
      insert_composer,
      mount,
      notify,
      open_dialog,
      open_floating_panel,
      open_image,
      open_url,
      toast,
   },
};
use sunbird_sdk::{Decoration, Slot};
use crate::exports::sunbird::plugin::ui_handler::Event as UiEvent;

const PLUGIN_VERSION: &str = "1.1.0";
const MAX_EVENT_JSON_BYTES: usize = 65_536;

const AI_PROVIDER_OPTIONS: &[(&str, &str)] = &[
   ("auto", "Auto (first installed)"),
   ("antigravity", "Antigravity [CLI]"),
   ("antigravity-desktop", "Antigravity [Desktop]"),
   ("codex", "OpenAI Codex [CLI]"),
   ("codex-desktop", "OpenAI Codex [Desktop]"),
   ("claude", "Claude Code [CLI]"),
   ("claude-desktop", "Claude [Desktop]"),
   ("opencode", "OpenCode [CLI]"),
   ("opencode-desktop", "OpenCode [Desktop]"),
   ("gemini", "Gemini [CLI]"),
   ("ollama", "Ollama [CLI]"),
   ("ollama-desktop", "Ollama [Desktop]"),
   ("orca", "Orca [CLI]"),
   ("orca-desktop", "Orca [Desktop]"),
   ("t3", "T3 Code [Desktop]"),
   ("cursor-cli", "Cursor Agent [CLI]"),
   ("cursor", "Cursor [Desktop]"),
   ("windsurf", "Windsurf [Desktop]"),
   ("vscode", "VS Code [Desktop]"),
   ("custom", "Custom executable / .exe / script"),
];

const EXEC_MODE_OPTIONS: &[(&str, &str)] = &[
   ("auto", "Auto"),
   ("cli", "CLI (prompt as argument)"),
   ("stdin", "Stdin (prompt on stdin)"),
   ("desktop", "Desktop app (launch detached)"),
];

struct Options {
   bridge_url:              String,
   bridge_token:            String,
   ai_provider:             String,
   ai_model:                String,
   ai_custom_bin:           String,
   ai_custom_args:          String,
   ai_exec_mode:            String,
   target_language:         String,
   show_hover_translate:    bool,
   show_hover_summarize:    bool,
   show_hover_ask_ai:       bool,
   forward_events:          bool,
   digest_limit:            usize,
   blocked_digest_channels: String,
}

impl Options {
   fn get_text(key: &str, default: &str) -> String {
      match settings::get(key) {
         settings::Value::Text(s) => s,
         _ => default.to_owned(),
      }
   }

   fn get_switch(key: &str, default: bool) -> bool {
      match settings::get(key) {
         settings::Value::Switch(b) => b,
         _ => default,
      }
   }

   fn get_stored_str(key: &str, fallback: &str) -> String {
      storage::get(key)
         .and_then(|raw| serde_json::from_str::<String>(&raw).ok().or(Some(raw)))
         .unwrap_or_else(|| fallback.to_owned())
   }

   fn load() -> Self {
      let target = Self::get_text("target_language", DEFAULT_LANG_CODE);
      let valid_target = if find_by_code(&target).is_some() {
         target
      } else {
         DEFAULT_LANG_CODE.to_owned()
      };
      let ai_custom_bin = Self::get_stored_str("ai_custom_bin", &Self::get_text("ai_custom_bin", ""));
      let ai_custom_args = Self::get_stored_str("ai_custom_args", &Self::get_text("ai_custom_args", ""));
      let ai_exec_mode = Self::get_stored_str("ai_exec_mode", &Self::get_text("ai_exec_mode", "auto"));
      let settings_url = Self::get_text("bridge_url", "");
      let bridge_url = if !settings_url.trim().is_empty() {
         settings_url.trim().to_owned()
      } else {
         let stored = Self::get_stored_str("bridge_url", "http://127.0.0.1:7842");
         if stored.trim().is_empty() {
            "http://127.0.0.1:7842".to_owned()
         } else {
            stored.trim().to_owned()
         }
      };
      let settings_token = Self::get_text("bridge_token", "");
      let bridge_token = if !settings_token.trim().is_empty() {
         settings_token.trim().to_owned()
      } else {
         Self::get_stored_str("bridge_token", "").trim().to_owned()
      };
      let digest_limit = Self::get_text("digest_limit", "100")
         .parse::<usize>()
         .ok()
         .filter(|n| matches!(n, 25 | 50 | 100))
         .unwrap_or(100);

      Self {
         bridge_url,
         bridge_token,
         ai_provider:             Self::get_text("ai_provider", "auto"),
         ai_model:                Self::get_text("ai_model", ""),
         ai_custom_bin,
         ai_custom_args,
         ai_exec_mode,
         target_language:         valid_target,
         show_hover_translate:    Self::get_switch("show_hover_translate", true),
         show_hover_summarize:    Self::get_switch("show_hover_summarize", true),
         show_hover_ask_ai:       Self::get_switch("show_hover_ask_ai", true),
         forward_events:          Self::get_switch("forward_events", true),
         digest_limit,
         blocked_digest_channels: Self::get_text("blocked_digest_channels", ""),
      }
   }
}

fn active_language() -> &'static Language {
   let code = load_last_target_lang();
   find_by_code(&code)
      .or_else(|| find_by_code(DEFAULT_LANG_CODE))
      .unwrap()
}

fn t() -> &'static i18n::UiStrings {
   i18n::strings(active_language().code)
}

fn dt() -> &'static i18n::DigestStrings {
   i18n::digest_strings(active_language().code)
}

fn ct() -> &'static i18n::ChatStrings {
   i18n::chat_strings(active_language().code)
}

fn define_settings_page() {
   let ui = t();
   let active_lang = active_language();
   let provider_choices: Vec<settings::Choice> = AI_PROVIDER_OPTIONS
      .iter()
      .map(|(v, l)| {
         let label = match *v {
            "auto" => ui.provider_auto,
            "custom" => ui.provider_custom,
            _ => *l,
         };
         settings::Choice {
            value: (*v).to_owned(),
            label: label.to_owned(),
         }
      })
      .collect();

   let fields = vec![
      settings::Field {
         key: "ai_provider".into(),
         title: ui.s_ai_provider_title.into(),
         description: Some(ui.s_ai_provider_desc.into()),
         kind: settings::FieldKind::Basic(settings::Kind::Select(settings::Select {
            options: provider_choices,
            default: "auto".into(),
         })),
      },
      settings::Field {
         key: "ai_model".into(),
         title: ui.s_model_title.into(),
         description: Some(ui.s_model_desc.into()),
         kind: settings::FieldKind::Basic(settings::Kind::Text(String::new())),
      },
      settings::Field {
         key: "target_language_picker".into(),
         title: active_lang.display_label(),
         description: Some(format!("{}\n{}", ui.s_lang_title, ui.s_lang_desc)),
         kind: settings::FieldKind::Basic(settings::Kind::Button(None)),
      },
      settings::Field {
         key: "digest_limit".into(),
         title: ui.s_digest_limit_title.into(),
         description: Some(ui.s_digest_limit_desc.into()),
         kind: settings::FieldKind::Basic(settings::Kind::Select(settings::Select {
            options: vec![
               settings::Choice { value: "25".into(), label: "25".into() },
               settings::Choice { value: "50".into(), label: "50".into() },
               settings::Choice { value: "100".into(), label: ui.digest_limit_max.into() },
            ],
            default: "100".into(),
         })),
      },
      settings::Field {
         key: "blocked_digest_channels".into(),
         title: ui.s_blocked_channels_title.into(),
         description: Some(ui.s_blocked_channels_desc.into()),
         kind: settings::FieldKind::Basic(settings::Kind::Text(String::new())),
      },
      settings::Field {
         key: "show_hover_translate".into(),
         title: ui.s_show_translate_title.into(),
         description: Some(ui.s_show_translate_desc.into()),
         kind: settings::FieldKind::Basic(settings::Kind::Switch(settings::SwitchSpec {
            default: true,
            holds: None,
         })),
      },
      settings::Field {
         key: "show_hover_summarize".into(),
         title: ui.s_show_summarize_title.into(),
         description: Some(ui.s_show_summarize_desc.into()),
         kind: settings::FieldKind::Basic(settings::Kind::Switch(settings::SwitchSpec {
            default: true,
            holds: None,
         })),
      },
      settings::Field {
         key: "show_hover_ask_ai".into(),
         title: ui.s_show_ask_ai_title.into(),
         description: Some(ui.s_show_ask_ai_desc.into()),
         kind: settings::FieldKind::Basic(settings::Kind::Switch(settings::SwitchSpec {
            default: true,
            holds: None,
         })),
      },
      settings::Field {
         key: "custom_tool_btn".into(),
         title: ui.btn_configure.into(),
         description: Some(format!("{}\n{}", ui.s_custom_exec_title, ui.s_custom_exec_desc)),
         kind: settings::FieldKind::Basic(settings::Kind::Button(None)),
      },
      settings::Field {
         key: "bridge_url".into(),
         title: ui.s_bridge_url_title.into(),
         description: Some(ui.s_bridge_url_desc.into()),
         kind: settings::FieldKind::Basic(settings::Kind::Text("http://127.0.0.1:7842".into())),
      },
      settings::Field {
         key: "bridge_token".into(),
         title: ui.s_bridge_token_title.into(),
         description: Some(ui.s_bridge_token_desc.into()),
         kind: settings::FieldKind::Basic(settings::Kind::Secret(String::new())),
      },
      settings::Field {
         key: "bridge_status_btn".into(),
         title: ui.s_status_title.into(),
         description: Some(ui.s_status_desc.into()),
         kind: settings::FieldKind::Basic(settings::Kind::Button(None)),
      },
      settings::Field {
         key: "forward_events".into(),
         title: ui.s_gateway_sync_title.into(),
         description: Some(ui.s_gateway_sync_desc.into()),
         kind: settings::FieldKind::Basic(settings::Kind::Switch(settings::SwitchSpec {
            default: true,
            holds: None,
         })),
      },
   ];
   settings::define_page(&fields);
}

fn register_ui_actions() -> Vec<Action> {
   let ui = t();
   let lang = active_language();
   let mut actions = Vec::new();
   let msg_action = MessageAction {
      row: icon_choice("AI", "Sparkles"),
      priority: 0,
      conditional: false,
      children: vec![
         icon_choice(&format!("{} {}", ui.ask_opt_translate_prefix, lang.native), "Language"),
         icon_choice(ui.ask_opt_summarize, "ListBullets"),
         icon_choice(ui.ask_opt_explain, "Book"),
      ],
   };
   if let Ok(a) = add_message_action(Hook::MsgAction.into(), &msg_action) {
      actions.push(a);
   }

   for (hook, label, icon) in [
      (Hook::TranslateButton, ui.btn_translate, "Language"),
      (Hook::SummarizeButton, ui.btn_summarize, "ListBullets"),
      (Hook::AiButton, ui.btn_ask_ai, "Sparkles"),
   ] {
      let btn = MessageAction {
         row: icon_choice(label, icon),
         priority: 0,
         conditional: true,
         children: vec![],
      };
      if let Ok(a) = add_message_button(hook.into(), &btn) {
         actions.push(a);
      }
   }

   let chan_menu = MenuAction {
      row: icon_choice(ui.menu_channel_digest, "ListBullets"),
      priority: 0,
      conditional: false,
      children: vec![],
   };
   if let Ok(a) = add_menu_action(Hook::ChannelMenu.into(), MenuTarget::Channel, &chan_menu) {
      actions.push(a);
   }
   if let Ok(a) = add_menu_action(Hook::UserMenu.into(), MenuTarget::User, &chan_menu) {
      actions.push(a);
   }
   actions
}

fn apply_language_globally() {
   define_settings_page();
   HELD.with(|h| {
      if let Some(held) = h.borrow_mut().as_mut() {
         held._actions = register_ui_actions();
      }
   });
   refresh_digest_ui();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hook {
   Sync,
   Rpc,
   Event,
   MsgAction,
   ChannelMenu,
   AiButton,
   NoteDecorate,
   SummarizeButton,
   TranslateButton,
   TranslateDialog,
   TranslateSearch,
   TranslateSelect,
   TranslateConfirm,
   TranslateCancel,
   CustomDialog,
   CustomBinInput,
   CustomArgsInput,
   CustomModeSelect,
   CustomSave,
   CustomCancel,
   ReportDialog,
   ReportCopy,
   ReportClose,
   ReportRegenerate,
   DigestTick,
   ChannelDecorate,
   HeaderDigestBtn,
   PanelOpenPrimary,
   PanelCancelPrimary,
   PanelRetryPrimary,
   PanelDismissPrimary,
   PanelOpenCenter,
   StatusDialog,
   StatusCancel,
   StatusRetry,
   StatusDismiss,
   StatusClose,
   CenterDialog,
   CenterClose,
   ReportTabSelect,
   UserMenu,
   ChatToggleBtn,
   ChatShortcut,
   ChatPanel,
   ChatScopeSelect,
   ChatContextToggle,
   ChatClear,
   ChatInput,
   ChatSend,
   ChatMsgAction(u16),
   CenterAction(u16),
   ReportLink(u16),
}

const REPORT_LINK_BASE: u32 = 1000;
const CENTER_ACTION_BASE: u32 = 2000;
const CHAT_ACTION_BASE: u32 = 3000;

impl From<Hook> for u32 {
   fn from(h: Hook) -> u32 {
      match h {
         Hook::Sync => 2,
         Hook::Rpc => 3,
         Hook::Event => 4,
         Hook::MsgAction => 5,
         Hook::ChannelMenu => 7,
         Hook::AiButton => 9,
         Hook::NoteDecorate => 10,
         Hook::SummarizeButton => 11,
         Hook::TranslateButton => 12,
         Hook::TranslateDialog => 13,
         Hook::TranslateSearch => 14,
         Hook::TranslateSelect => 15,
         Hook::TranslateConfirm => 16,
         Hook::TranslateCancel => 17,
         Hook::CustomDialog => 18,
         Hook::CustomBinInput => 19,
         Hook::CustomArgsInput => 20,
         Hook::CustomModeSelect => 21,
         Hook::CustomSave => 22,
         Hook::CustomCancel => 23,
         Hook::ReportDialog => 24,
         Hook::ReportCopy => 25,
         Hook::ReportClose => 26,
         Hook::ReportRegenerate => 27,
         Hook::DigestTick => 28,
         Hook::ChannelDecorate => 29,
         Hook::HeaderDigestBtn => 30,
         Hook::PanelOpenPrimary => 31,
         Hook::PanelCancelPrimary => 32,
         Hook::PanelRetryPrimary => 33,
         Hook::PanelDismissPrimary => 34,
         Hook::PanelOpenCenter => 35,
         Hook::StatusDialog => 36,
         Hook::StatusCancel => 37,
         Hook::StatusRetry => 38,
         Hook::StatusDismiss => 39,
         Hook::StatusClose => 40,
         Hook::CenterDialog => 41,
         Hook::CenterClose => 42,
         Hook::ReportTabSelect => 43,
         Hook::UserMenu => 44,
         Hook::ChatToggleBtn => 45,
         Hook::ChatShortcut => 46,
         Hook::ChatPanel => 47,
         Hook::ChatScopeSelect => 48,
         Hook::ChatContextToggle => 49,
         Hook::ChatClear => 50,
         Hook::ChatInput => 51,
         Hook::ChatSend => 52,
         Hook::ChatMsgAction(idx) => CHAT_ACTION_BASE + u32::from(idx),
         Hook::CenterAction(idx) => CENTER_ACTION_BASE + u32::from(idx),
         Hook::ReportLink(idx) => REPORT_LINK_BASE + u32::from(idx),
      }
   }
}

impl TryFrom<u32> for Hook {
   type Error = ();
   fn try_from(v: u32) -> Result<Self, ()> {
      if v >= REPORT_LINK_BASE && v < REPORT_LINK_BASE + 512 {
         return Ok(Hook::ReportLink((v - REPORT_LINK_BASE) as u16));
      }
      if v >= CENTER_ACTION_BASE && v < CENTER_ACTION_BASE + 256 {
         return Ok(Hook::CenterAction((v - CENTER_ACTION_BASE) as u16));
      }
      if v >= CHAT_ACTION_BASE && v < CHAT_ACTION_BASE + 256 {
         return Ok(Hook::ChatMsgAction((v - CHAT_ACTION_BASE) as u16));
      }
      match v {
         2 => Ok(Hook::Sync),
         3 => Ok(Hook::Rpc),
         4 => Ok(Hook::Event),
         5 => Ok(Hook::MsgAction),
         7 => Ok(Hook::ChannelMenu),
         9 => Ok(Hook::AiButton),
         10 => Ok(Hook::NoteDecorate),
         11 => Ok(Hook::SummarizeButton),
         12 => Ok(Hook::TranslateButton),
         13 => Ok(Hook::TranslateDialog),
         14 => Ok(Hook::TranslateSearch),
         15 => Ok(Hook::TranslateSelect),
         16 => Ok(Hook::TranslateConfirm),
         17 => Ok(Hook::TranslateCancel),
         18 => Ok(Hook::CustomDialog),
         19 => Ok(Hook::CustomBinInput),
         20 => Ok(Hook::CustomArgsInput),
         21 => Ok(Hook::CustomModeSelect),
         22 => Ok(Hook::CustomSave),
         23 => Ok(Hook::CustomCancel),
         24 => Ok(Hook::ReportDialog),
         25 => Ok(Hook::ReportCopy),
         26 => Ok(Hook::ReportClose),
         27 => Ok(Hook::ReportRegenerate),
         28 => Ok(Hook::DigestTick),
         29 => Ok(Hook::ChannelDecorate),
         30 => Ok(Hook::HeaderDigestBtn),
         31 => Ok(Hook::PanelOpenPrimary),
         32 => Ok(Hook::PanelCancelPrimary),
         33 => Ok(Hook::PanelRetryPrimary),
         34 => Ok(Hook::PanelDismissPrimary),
         35 => Ok(Hook::PanelOpenCenter),
         36 => Ok(Hook::StatusDialog),
         37 => Ok(Hook::StatusCancel),
         38 => Ok(Hook::StatusRetry),
         39 => Ok(Hook::StatusDismiss),
         40 => Ok(Hook::StatusClose),
         41 => Ok(Hook::CenterDialog),
         42 => Ok(Hook::CenterClose),
         43 => Ok(Hook::ReportTabSelect),
         44 => Ok(Hook::UserMenu),
         45 => Ok(Hook::ChatToggleBtn),
         46 => Ok(Hook::ChatShortcut),
         47 => Ok(Hook::ChatPanel),
         48 => Ok(Hook::ChatScopeSelect),
         49 => Ok(Hook::ChatContextToggle),
         50 => Ok(Hook::ChatClear),
         51 => Ok(Hook::ChatInput),
         52 => Ok(Hook::ChatSend),
         _ => Err(()),
      }
   }
}

struct DiscordMcp;

struct Held {
   _subs:     Vec<gateway::Subscription>,
   _actions:  Vec<Action>,
   _mounted:  Vec<Mounted>,
   looks:     Vec<appearance::Look>,
   tweaks:    Vec<(String, tweaks::Held)>,
}

#[derive(Clone, Debug)]
enum ChatActionStatus {
   Pending,
   Executed(String),
   Cancelled,
}

#[derive(Clone)]
struct ChatTurn {
   role:          String,
   content:       String,
   provider:      Option<String>,
   ts:            u64,
   draft:         Option<String>,
   actions:       Vec<(ProposedAction, ChatActionStatus)>,
}

#[derive(Clone)]
enum ChatMsgActionKind {
   Copy(String),
   Insert(String),
   ConfirmAction(usize, usize),
   CancelAction(usize, usize),
}

struct ChatRunningTask {
   task_id:    String,
   scope_key:  String,
   started_at: u64,
}

struct ChatPanelUi {
   _mounted:         Mounted,
   location_node:    Node,
   scope_node:       Option<Node>,
   context_btn:      Option<Node>,
   messages_col:     Node,
   message_children: Vec<Node>,
   status_node:      Node,
   input_node:       Node,
   send_btn:         Node,
}

struct ChatState {
   panel:           Option<ChatPanelUi>,
   scope:           String,
   include_context: bool,
   input_text:      String,
   scope_key:       String,
   location_label:  String,
   turns:           Vec<ChatTurn>,
   running:         Option<ChatRunningTask>,
   msg_actions:     Vec<ChatMsgActionKind>,
}

impl Default for ChatState {
   fn default() -> Self {
      Self {
         panel:           None,
         scope:           "channel".to_owned(),
         include_context: true,
         input_text:      String::new(),
         scope_key:       "global".to_owned(),
         location_label:  "Global".to_owned(),
         turns:           Vec::new(),
         running:         None,
         msg_actions:     Vec::new(),
      }
   }
}

struct TranslateModalState {
   _mounted:    Mounted,
   select_node: Node,
   count_node:  Node,
   selected:    String,
}

struct CustomModalState {
   _mounted: Mounted,
   bin:      String,
   args:     String,
   mode:     String,
}

struct ReportModalState {
   _mounted:         Mounted,
   body:             String,
   sections:         Vec<(String, String)>,
   media:            Vec<MediaItem>,
   selected_tab:     String,
   tabs_node:        Option<Node>,
   tab_entries:      Vec<SelectEntry>,
   content_col:      Node,
   content_children: Vec<Node>,
   links:            Vec<(String, bool)>,
   channel_id:       Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DigestStatus {
   Fetching,
   Running,
   Ready,
   Error,
}

struct ChannelDigest {
   channel_id:    String,
   channel_name:  String,
   guild_id:      Option<String>,
   guild_name:    Option<String>,
   task_id:       Option<String>,
   status:        DigestStatus,
   started_at:    u64,
   updated_at:    u64,
   message_count: usize,
   provider:      Option<String>,
   result:        Option<String>,
   error:         Option<String>,
   entities:      ResolvedEntities,
   unseen:        bool,
   reconnecting:  bool,
   offline_since: Option<u64>,
   generation:    u64,
}

impl ChannelDigest {
   fn location_label(&self) -> String {
      let ch = if self.channel_name.starts_with('#') || self.channel_name.starts_with("DM") {
         self.channel_name.clone()
      } else {
         format!("#{}", self.channel_name)
      };
      match self.guild_name.as_deref().filter(|s| !s.is_empty()) {
         Some(g) => format!("{ch} · {g}"),
         None => ch,
      }
   }

   fn is_active(&self) -> bool {
      matches!(self.status, DigestStatus::Fetching | DigestStatus::Running)
   }

   fn is_panel_visible(&self) -> bool {
      self.is_active()
         || matches!(self.status, DigestStatus::Error)
         || (self.status == DigestStatus::Ready && self.unseen)
   }
}

struct HeaderDigestState {
   _mounted: Mounted,
   button:   Node,
}

struct StatusModalState {
   _mounted:      Mounted,
   channel_id:    String,
   status_node:   Node,
   progress_node: Option<Node>,
}

#[derive(Clone)]
enum CenterActionKind {
   Open(String),
   Cancel(String),
   Retry(String),
   Dismiss(String),
}

struct CenterModalState {
   _mounted: Mounted,
   actions:  Vec<CenterActionKind>,
}

const MAX_NOTES: usize = 120;
const MAX_DIGESTS: usize = 30;
const DIGEST_HARD_TIMEOUT_MS: u64 = 300_000;
const DIGEST_OFFLINE_TIMEOUT_MS: u64 = 90_000;

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
   static NOTES: RefCell<Vec<(Snowflake, String)>> = const { RefCell::new(Vec::new()) };
   static DECORATOR: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static CHANNEL_DECORATOR: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static USER_PANEL: RefCell<Option<UserPanel>> = const { RefCell::new(None) };
   static HEADER_DIGEST: RefCell<Option<HeaderDigestState>> = const { RefCell::new(None) };
   static DIGESTS: RefCell<Vec<ChannelDigest>> = const { RefCell::new(Vec::new()) };
   static DIGEST_GEN: RefCell<u64> = const { RefCell::new(1) };
   static PANEL_PRIMARY_CHANNEL: RefCell<Option<String>> = const { RefCell::new(None) };
   static LAST_PLACE_CHANNEL: RefCell<Option<Snowflake>> = const { RefCell::new(None) };
   static DIGEST_SYNCED: RefCell<bool> = const { RefCell::new(false) };
   static TRANSLATE_MODAL: RefCell<Option<TranslateModalState>> = const { RefCell::new(None) };
   static CUSTOM_MODAL: RefCell<Option<CustomModalState>> = const { RefCell::new(None) };
   static REPORT_MODAL: RefCell<Option<ReportModalState>> = const { RefCell::new(None) };
   static STATUS_MODAL: RefCell<Option<StatusModalState>> = const { RefCell::new(None) };
   static CENTER_MODAL: RefCell<Option<CenterModalState>> = const { RefCell::new(None) };
   static CHAT_STATE: RefCell<Option<ChatState>> = const { RefCell::new(None) };
}

fn migrate_legacy_connection_settings() {
   if Options::get_text("bridge_token", "").trim().is_empty() {
      let legacy = Options::get_stored_str("bridge_token", "");
      if !legacy.trim().is_empty() {
         let _ = settings::set("bridge_token", &settings::Value::Text(legacy.trim().to_owned()));
      }
   }
   let current_url = Options::get_text("bridge_url", "");
   if current_url.trim().is_empty() {
      let legacy_url = Options::get_stored_str("bridge_url", "");
      if !legacy_url.trim().is_empty() && is_loopback_url(legacy_url.trim()) {
         let _ = settings::set("bridge_url", &settings::Value::Text(legacy_url.trim().to_owned()));
      }
   }
}

fn load_last_target_lang() -> String {
   if let Some(code) = storage::get("last_target_lang")
      .and_then(|raw| serde_json::from_str::<String>(&raw).ok().or(Some(raw)))
      .map(|s| s.trim().to_owned())
      .filter(|c| find_by_code(c).is_some())
   {
      return code;
   }
   let from_settings = Options::load().target_language;
   if find_by_code(&from_settings).is_some() {
      return from_settings;
   }
   DEFAULT_LANG_CODE.to_owned()
}

fn save_last_target_lang(code: &str) {
   if let Ok(json) = serde_json::to_string(code) {
      let _ = storage::set("last_target_lang", &json);
   }
}

fn push_tracked(root: &Node, children: &mut Vec<Node>, node: Node) {
   root.insert(&node, None);
   children.push(node);
}

fn push_report_text(root: &Node, children: &mut Vec<Node>, value: String, style: TextStyle) {
   if value.is_empty() {
      return;
   }
   if let Ok(n) = Node::create(
      Hook::ReportDialog.into(),
      &Component::Text(Text { value, style, color: None }),
   ) {
      push_tracked(root, children, n);
   }
}

fn push_report_code(root: &Node, children: &mut Vec<Node>, code: String, highlight: bool) {
   if code.is_empty() {
      return;
   }
   if let Ok(n) = Node::create(
      Hook::ReportDialog.into(),
      &Component::Text(Text {
         value: code,
         style: TextStyle::Code,
         color: None,
      }),
   ) {
      if highlight {
         let _ = n.set_code_highlight(true);
      }
      push_tracked(root, children, n);
   }
}

fn push_report_markup(root: &Node, children: &mut Vec<Node>, markdown: String) {
   let trimmed = markdown.trim();
   if trimmed.is_empty() {
      return;
   }
   match Node::create_markup(Hook::ReportDialog.into(), trimmed) {
      Ok(n) => push_tracked(root, children, n),
      Err(_) => push_report_text(root, children, strip_inline_markdown(trimmed), TextStyle::Body),
   }
}

#[derive(Clone, Default)]
struct ResolvedEntities {
   users:    Vec<(String, String)>,
   channels: Vec<(String, String)>,
   roles:    Vec<(String, String)>,
   media:    Vec<MediaItem>,
}

impl ResolvedEntities {
   fn to_json(&self) -> serde_json::Value {
      serde_json::json!({
         "users": self.users,
         "channels": self.channels,
         "roles": self.roles,
         "media": self.media.iter().map(MediaItem::to_json).collect::<Vec<_>>(),
      })
   }

   fn from_json(v: &serde_json::Value) -> Self {
      let pairs = |key: &str| -> Vec<(String, String)> {
         v.get(key)
            .and_then(|a| a.as_array())
            .map(|arr| {
               arr.iter()
                  .filter_map(|p| {
                     let items = p.as_array()?;
                     Some((items.first()?.as_str()?.to_owned(), items.get(1)?.as_str()?.to_owned()))
                  })
                  .collect()
            })
            .unwrap_or_default()
      };
      let media = v
         .get("media")
         .and_then(|a| a.as_array())
         .map(|arr| arr.iter().filter_map(MediaItem::from_json).collect())
         .unwrap_or_default();
      Self {
         users: pairs("users"),
         channels: pairs("channels"),
         roles: pairs("roles"),
         media,
      }
   }
}

fn register_media_item(
   media: &mut Vec<MediaItem>,
   url: &str,
   label_hint: Option<&str>,
   width: u32,
   height: u32,
   is_video: bool,
) -> Option<u32> {
   if !is_discord_media_url(url) {
      return None;
   }
   let key = canonical_media_key(url);
   if let Some(existing) = media.iter_mut().find(|m| canonical_media_key(&m.url) == key) {
      if existing.width == 0 && width > 0 {
         existing.width = width;
         existing.height = height;
      }
      return Some(existing.id);
   }
   let id = (media.len() as u32) + 1;
   let clean_label = label_hint
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(|fname| {
         let short = if fname.chars().count() > 36 {
            let prefix: String = fname.chars().take(33).collect();
            format!("{prefix}…")
         } else {
            fname.to_owned()
         };
         if is_video && !short.starts_with('▶') {
            format!("▶ {short}")
         } else {
            short
         }
      })
      .unwrap_or_else(|| friendly_link_label(url));
   media.push(MediaItem {
      id,
      url: url.to_owned(),
      label: clean_label,
      width,
      height,
      is_video,
   });
   Some(id)
}

fn resolve_media_for_url(media: &[MediaItem], label_hint: &str, url: &str) -> MediaItem {
   let key = canonical_media_key(url);
   if let Some(found) = media.iter().find(|m| canonical_media_key(&m.url) == key) {
      return found.clone();
   }
   let ext = url_path_ext(url);
   let is_video = matches!(ext.as_str(), "mp4" | "mov" | "webm" | "mkv");
   let label = if label_hint.is_empty()
      || label_hint.starts_with("http://")
      || label_hint.starts_with("https://")
      || label_hint.len() > 44
   {
      friendly_link_label(url)
   } else {
      label_hint.to_owned()
   };
   MediaItem {
      id: 0,
      url: url.to_owned(),
      label,
      width: 0,
      height: 0,
      is_video,
   }
}

fn push_media_gallery(
   root: &Node,
   children: &mut Vec<Node>,
   links: &mut Vec<(String, bool)>,
   seen_media: &mut Vec<String>,
   items: &[MediaItem],
) {
   let mut unique: Vec<&MediaItem> = Vec::new();
   for item in items {
      let key = canonical_media_key(&item.url);
      if seen_media.iter().any(|k| k == &key) {
         continue;
      }
      seen_media.push(key);
      unique.push(item);
   }
   if unique.is_empty() {
      return;
   }

   let (max_w, max_h) = if unique.len() == 1 {
      (460, 260)
   } else {
      (230, 170)
   };

   // Render proportional previews in a wrapping horizontal row (exact aspect ratio -> zero overlap/gaps)
   let mut preview_nodes = Vec::new();
   let mut button_items: Vec<&MediaItem> = Vec::new();
   for item in &unique {
      let dims = (item.width > 0 && item.height > 0).then_some((item.width, item.height));
      if let Some((preview_url, width, height, _)) = media_preview_spec(&item.url, dims, max_w, max_h) {
         if let Ok(img) = Node::create(
            Hook::ReportDialog.into(),
            &Component::Image(Image {
               url: preview_url,
               width,
               height,
            }),
         ) {
            preview_nodes.push(img);
            if item.is_video {
               button_items.push(item);
            }
            continue;
         }
      }
      button_items.push(item);
   }
   if preview_nodes.len() == 1 {
      push_tracked(root, children, preview_nodes.remove(0));
   } else if preview_nodes.len() > 1 {
      if let Ok(row) = Node::create(
         Hook::ReportDialog.into(),
         &Component::Row(Stack {
            gap: Space::Sm,
            align: Align::End,
            wrap: true,
         }),
      ) {
         for img in preview_nodes {
            row.insert(&img, None);
         }
         push_tracked(root, children, row);
      }
   }

   // Only show pill buttons for videos or items that could not render an inline preview
   if !button_items.is_empty() {
      if let Ok(btn_row) = Node::create(
         Hook::ReportDialog.into(),
         &Component::Row(Stack {
            gap: Space::Xs,
            align: Align::Center,
            wrap: true,
         }),
      ) {
         let mut added = 0usize;
         for item in button_items {
            if links.len() >= 512 {
               break;
            }
            let idx = links.len() as u16;
            let is_image = !item.is_video && is_discord_media_url(&item.url);
            links.push((item.url.clone(), is_image));
            if let Ok(btn) = Node::create(
               Hook::ReportLink(idx).into(),
               &Component::Button(Button {
                  label: item.label.clone(),
                  icon: Some(Icon::Mana(if item.is_video {
                     "Play".to_owned()
                  } else {
                     "BrowserLink".to_owned()
                  })),
                  style: ButtonStyle::Pill,
                  active: false,
                  disabled: false,
               }),
            ) {
               btn_row.insert(&btn, None);
               added += 1;
            }
         }
         if added > 0 {
            push_tracked(root, children, btn_row);
         }
      }
   }
}

fn push_standalone_link_button(
   root: &Node,
   children: &mut Vec<Node>,
   links: &mut Vec<(String, bool)>,
   seen_media: &mut Vec<String>,
   url: String,
) {
   let key = canonical_media_key(&url);
   if seen_media.iter().any(|k| k == &key) || links.len() >= 512 {
      return;
   }
   seen_media.push(key);
   let idx = links.len() as u16;
   let label = friendly_link_label(&url);
   links.push((url, false));
   if let Ok(btn) = Node::create(
      Hook::ReportLink(idx).into(),
      &Component::Button(Button {
         label,
         icon: Some(Icon::Mana("BrowserLink".to_owned())),
         style: ButtonStyle::Pill,
         active: false,
         disabled: false,
      }),
   ) {
      push_tracked(root, children, btn);
   }
}

fn collect_line_media(
   raw_line: &str,
   media: &[MediaItem],
) -> (String, Vec<MediaItem>) {
   let (cleaned, token_ids) = extract_media_tokens(raw_line);
   let mut found = Vec::new();
   for id in token_ids {
      if let Some(item) = media.iter().find(|m| m.id == id) {
         found.push(item.clone());
      }
   }
   for (lbl, u) in extract_links(&cleaned) {
      if is_discord_media_url(&u) {
         found.push(resolve_media_for_url(media, &lbl, &u));
      }
   }
   (cleaned, found)
}

fn render_table_into(
   root: &Node,
   children: &mut Vec<Node>,
   table_lines: &[&str],
   media: &[MediaItem],
   links: &mut Vec<(String, bool)>,
   seen_media: &mut Vec<String>,
) {
   let (headers, rows) = parse_markdown_table(table_lines);
   if headers.is_empty() {
      return;
   }
   if let Some(ascii) = format_compact_ascii_table(&headers, &rows) {
      push_report_code(root, children, ascii, false);
      return;
   }
   // Wide or link-rich table: render each row losslessly as rich native Discord Markup
   // with contextual media previews directly under the row that references them.
   for row in &rows {
      let mut row_media = Vec::new();
      let mut parts = Vec::new();
      for (col_idx, header) in headers.iter().enumerate() {
         let raw_val = row.get(col_idx).map(String::as_str).unwrap_or("").trim();
         if raw_val.is_empty() || raw_val == "—" || raw_val == "-" {
            continue;
         }
         let (clean_val, cell_media) = collect_line_media(raw_val, media);
         row_media.extend(cell_media);
         let val_trimmed = clean_val.trim();
         if val_trimmed.is_empty() {
            continue;
         }
         let clean_h = strip_inline_markdown(header);
         if col_idx == 0 {
            parts.push(format!("**{val_trimmed}**"));
         } else if !clean_h.is_empty() {
            parts.push(format!("**{clean_h}:** {val_trimmed}"));
         } else {
            parts.push(val_trimmed.to_owned());
         }
      }
      if !parts.is_empty() {
         push_report_markup(root, children, format!("• {}", parts.join(" · ")));
      }
      if !row_media.is_empty() {
         push_media_gallery(root, children, links, seen_media, &row_media);
      }
   }
}

fn render_rich_markdown_into(
   root: &Node,
   children: &mut Vec<Node>,
   markdown: &str,
   media: &[MediaItem],
   links: &mut Vec<(String, bool)>,
   seen_media: &mut Vec<String>,
) {
   let lines: Vec<&str> = markdown.lines().collect();
   let mut i = 0usize;
   let mut markup_buf = String::new();
   let mut has_content = false;

   let flush_markup = |buf: &mut String, has_content: &mut bool, children: &mut Vec<Node>| {
      let trimmed = buf.trim();
      if !trimmed.is_empty() {
         push_report_markup(root, children, trimmed.to_owned());
         *has_content = true;
      }
      buf.clear();
   };

   while i < lines.len() {
      let raw_line = lines[i];
      let trimmed = raw_line.trim();

      // Fenced code blocks -> syntax-highlighted native Code node
      if trimmed.starts_with("```") {
         flush_markup(&mut markup_buf, &mut has_content, children);
         i += 1;
         let mut code_buf = String::new();
         while i < lines.len() && !lines[i].trim().starts_with("```") {
            if !code_buf.is_empty() {
               code_buf.push('\n');
            }
            code_buf.push_str(lines[i]);
            i += 1;
         }
         if i < lines.len() {
            i += 1;
         }
         let code = code_buf.trim_end().to_owned();
         if !code.is_empty() {
            push_report_code(root, children, code, true);
            has_content = true;
         }
         continue;
      }

      // Markdown tables (`| a | b |` followed by `| --- | --- |`)
      if trimmed.contains('|') && i + 1 < lines.len() && is_table_separator_line(lines[i + 1]) {
         flush_markup(&mut markup_buf, &mut has_content, children);
         let mut table_lines = vec![raw_line, lines[i + 1]];
         i += 2;
         while i < lines.len() {
            let t = lines[i].trim();
            if t.is_empty() || !t.contains('|') {
               break;
            }
            table_lines.push(lines[i]);
            i += 1;
         }
         render_table_into(root, children, &table_lines, media, links, seen_media);
         has_content = true;
         continue;
      }

      // Horizontal rule
      if trimmed == "---" || trimmed == "***" || trimmed == "___" {
         flush_markup(&mut markup_buf, &mut has_content, children);
         if has_content {
            if let Ok(div) = Node::create(Hook::ReportDialog.into(), &Component::Divider) {
               push_tracked(root, children, div);
            }
         }
         i += 1;
         continue;
      }

      // Standalone URL line -> contextual media gallery or clean clickable button
      if (trimmed.starts_with("https://") || trimmed.starts_with("http://")) && !trimmed.contains(' ') {
         flush_markup(&mut markup_buf, &mut has_content, children);
         let url = trimmed
            .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ')' | '>'))
            .to_owned();
         if is_gif_url(&url) {
            i += 1;
            continue;
         }
         if is_discord_media_url(&url) {
            let item = resolve_media_for_url(media, "", &url);
            push_media_gallery(root, children, links, seen_media, &[item]);
         } else {
            push_standalone_link_button(root, children, links, seen_media, url);
         }
         has_content = true;
         i += 1;
         continue;
      }

      // Blank line separates paragraphs cleanly
      if trimmed.is_empty() {
         flush_markup(&mut markup_buf, &mut has_content, children);
         i += 1;
         continue;
      }

      let (cleaned_line, line_media) = collect_line_media(raw_line, media);
      if !cleaned_line.trim().is_empty() {
         if !markup_buf.is_empty() {
            markup_buf.push('\n');
         }
         markup_buf.push_str(&cleaned_line);
      }

      if !line_media.is_empty() {
         flush_markup(&mut markup_buf, &mut has_content, children);
         push_media_gallery(root, children, links, seen_media, &line_media);
         has_content = true;
      }

      i += 1;
   }

   flush_markup(&mut markup_buf, &mut has_content, children);
}

fn populate_report_content(
   content_col: &Node,
   sections: &[(String, String)],
   media: &[MediaItem],
   selected_tab: &str,
   links: &mut Vec<(String, bool)>,
   children: &mut Vec<Node>,
) {
   for child in children.drain(..) {
      content_col.remove(&child);
   }
   links.clear();
   let mut seen_media = Vec::new();

   if selected_tab == "all" || sections.len() <= 1 {
      for (idx, (sec_title, sec_body)) in sections.iter().enumerate() {
         if idx > 0 {
            if let Ok(div) = Node::create(Hook::ReportDialog.into(), &Component::Divider) {
               push_tracked(content_col, children, div);
            }
         }
         if !sec_title.is_empty() {
            push_report_text(content_col, children, sec_title.clone(), TextStyle::Heading);
         }
         render_rich_markdown_into(content_col, children, sec_body, media, links, &mut seen_media);
      }
   } else if let Ok(sec_idx) = selected_tab.parse::<usize>() {
      if let Some((sec_title, sec_body)) = sections.get(sec_idx) {
         if !sec_title.is_empty() {
            push_report_text(content_col, children, sec_title.clone(), TextStyle::Heading);
         }
         render_rich_markdown_into(content_col, children, sec_body, media, links, &mut seen_media);
      }
   }
}

fn open_report_dialog(
   title: String,
   subtitle: String,
   body: String,
   entities: &ResolvedEntities,
   channel_id: Option<String>,
) {
   let ui = t();
   let ds = dt();
   let Ok(root) = Node::create(
      Hook::ReportDialog.into(),
      &Component::Column(Stack {
         gap: Space::Md,
         align: Align::Stretch,
         wrap: false,
      }),
   ) else {
      return;
   };

   let now_ms = host::now();
   let now_secs = (now_ms / 1000) as i64;
   let offset_secs = i64::from(host::local_offset(now_ms).unwrap_or(0));
   let sanitized = sanitize_report_text(&body);
   let normalized = resolve_discord_syntax(
      &sanitized,
      &entities.users,
      &entities.channels,
      &entities.roles,
      offset_secs,
      now_secs,
   );
   let sections = split_report_sections(&normalized);

   // Compact metadata badge bar
   let badge_parts: Vec<&str> = subtitle
      .split('·')
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .collect();
   let titled_sections = sections.iter().filter(|(t, _)| !t.is_empty()).count();
   if !badge_parts.is_empty() || titled_sections >= 2 {
      if let Ok(badge_row) = Node::create(
         Hook::ReportDialog.into(),
         &Component::Row(Stack {
            gap: Space::Xs,
            align: Align::Center,
            wrap: true,
         }),
      ) {
         let mut inserted_badge = false;
         for part in badge_parts {
            if let Ok(b) = Node::create_badge(
               Hook::ReportDialog.into(),
               &Badge {
                  text: part.to_owned(),
                  color: None,
               },
            ) {
               badge_row.insert(&b, None);
               inserted_badge = true;
            }
         }
         if titled_sections >= 2 {
            let sec_label = if active_language().code.starts_with("es") {
               format!("{titled_sections} secciones")
            } else {
               format!("{titled_sections} sections")
            };
            if let Ok(b) = Node::create_badge(
               Hook::ReportDialog.into(),
               &Badge {
                  text: sec_label,
                  color: None,
               },
            ) {
               badge_row.insert(&b, None);
               inserted_badge = true;
            }
         }
         if inserted_badge {
            root.insert(&badge_row, None);
         }
      }
   }

   // Interactive section navigation tabs when there are 2+ titled sections
   let mut tabs_node = None;
   let mut tab_entries = Vec::new();
   if titled_sections >= 2 {
      let all_label = if active_language().code.starts_with("es") {
         "Todo"
      } else {
         "All"
      };
      tab_entries.push(SelectEntry {
         value: "all".to_owned(),
         label: all_label.to_owned(),
      });
      for (idx, (sec_title, _)) in sections.iter().enumerate() {
         if sec_title.is_empty() {
            continue;
         }
         let short = if sec_title.chars().count() > 26 {
            let clipped: String = sec_title.chars().take(25).collect();
            format!("{clipped}…")
         } else {
            sec_title.clone()
         };
         tab_entries.push(SelectEntry {
            value: idx.to_string(),
            label: short,
         });
      }
      if let Ok(t_node) = Node::create_tabs(
         Hook::ReportTabSelect.into(),
         &Select {
            entries: tab_entries.clone(),
            selected: Some("all".to_owned()),
         },
      ) {
         root.insert(&t_node, None);
         tabs_node = Some(t_node);
      }
   }

   let Ok(content_col) = Node::create(
      Hook::ReportDialog.into(),
      &Component::Column(Stack {
         gap: Space::Sm,
         align: Align::Stretch,
         wrap: false,
      }),
   ) else {
      return;
   };
   let mut links = Vec::new();
   let mut content_children = Vec::new();
   populate_report_content(
      &content_col,
      &sections,
      &entities.media,
      "all",
      &mut links,
      &mut content_children,
   );
   root.insert(&content_col, None);

   let Ok(footer) = Node::create(
      Hook::ReportDialog.into(),
      &Component::Row(Stack {
         gap: Space::Sm,
         align: Align::Center,
         wrap: false,
      }),
   ) else {
      return;
   };
   if channel_id.is_some() {
      if let Ok(regen_btn) = Node::create(
         Hook::ReportRegenerate.into(),
         &Component::Button(Button {
            label: ds.btn_regenerate.to_owned(),
            icon: None,
            style: ButtonStyle::Secondary,
            active: false,
            disabled: false,
         }),
      ) {
         footer.insert(&regen_btn, None);
      }
   }
   if let Ok(copy_btn) = Node::create(
      Hook::ReportCopy.into(),
      &Component::Button(Button {
         label: ui.btn_copy.to_owned(),
         icon: None,
         style: ButtonStyle::Secondary,
         active: false,
         disabled: false,
      }),
   ) {
      footer.insert(&copy_btn, None);
   }
   if let Ok(close_btn) = Node::create(
      Hook::ReportClose.into(),
      &Component::Button(Button {
         label: ui.btn_close.to_owned(),
         icon: None,
         style: ButtonStyle::Primary,
         active: false,
         disabled: false,
      }),
   ) {
      footer.insert(&close_btn, None);
   }
   if let Ok(mounted) = open_dialog(
      &Dialog {
         title,
         subtitle: Some(subtitle),
         size: DialogSize::Large,
      },
      &root,
      Some(&footer),
   ) {
      REPORT_MODAL.with_borrow_mut(|slot| {
         *slot = Some(ReportModalState {
            _mounted: mounted,
            body,
            sections,
            media: entities.media.clone(),
            selected_tab: "all".to_owned(),
            tabs_node,
            tab_entries,
            content_col,
            content_children,
            links,
            channel_id,
         });
      });
   }
}

async fn lookup_cached_user_name(id: &str) -> Option<String> {
   // Phoenix SQLite `users` keys are 20-digit zero-padded snowflakes.
   let padded = format!("{id:0>20}");
   if let Ok(rows) = stores::sql(
      "SELECT CAST(v AS TEXT) FROM users WHERE k = ? LIMIT 1".to_owned(),
      vec![padded],
   )
   .await
   {
      if let Some(cell) = rows.rows.first().and_then(|r| r.first()) {
         let text = match cell {
            stores::Cell::Text(s) => Some(s.as_str()),
            stores::Cell::Blob(b) => std::str::from_utf8(b).ok(),
            _ => None,
         };
         if let Some(val) = text.and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()) {
            for k in ["global_name", "username"] {
               if let Some(name) = val.get(k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                  return Some(name.to_owned());
               }
            }
         }
      }
   }
   // Fallback to Discord API for uncached users
   if let Ok(resp) = discord::get(format!("/users/{id}")).await {
      if let Ok(val) = serde_json::from_str::<serde_json::Value>(&resp.body) {
         for k in ["global_name", "username"] {
            if let Some(name) = val.get(k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
               return Some(name.to_owned());
            }
         }
      }
   }
   None
}

async fn lookup_cached_channel(id: &str) -> Option<(Option<String>, Option<String>)> {
   // Phoenix SQLite `channels` keys are `{guild_id:0>20}:{channel_id:0>20}`.
   let pattern = format!("%:{id:0>20}");
   let rows = stores::sql(
      "SELECT CAST(v AS TEXT) FROM channels WHERE k LIKE ? LIMIT 1".to_owned(),
      vec![pattern],
   )
   .await
   .ok()?;
   let cell = rows.rows.first()?.first()?;
   let text = match cell {
      stores::Cell::Text(s) => s.as_str(),
      stores::Cell::Blob(b) => std::str::from_utf8(b).ok()?,
      _ => return None,
   };
   let val: serde_json::Value = serde_json::from_str(text).ok()?;
   let name = val
      .get("name")
      .and_then(|v| v.as_str())
      .filter(|s| !s.trim().is_empty())
      .map(str::to_owned);
   let guild_id = val
      .get("guild_id")
      .and_then(|v| v.as_str())
      .filter(|s| !s.trim().is_empty())
      .map(str::to_owned);
   Some((name, guild_id))
}

async fn fetch_channel_messages(
   channel_id: &str,
   limit: usize,
) -> Result<(Vec<(String, String, String)>, ResolvedEntities), String> {
   let resp = discord::get(format!("/channels/{channel_id}/messages?limit={limit}"))
      .await
      .map_err(|e| format!("Discord read error: {e:?}"))?;
   let list: Vec<serde_json::Value> =
      serde_json::from_str(&resp.body).map_err(|e| format!("JSON parse error: {e}"))?;

   let mut entities = ResolvedEntities::default();
   fn push_user(users: &mut Vec<(String, String)>, u: &serde_json::Value) {
      if let Some(id) = u.get("id").and_then(|v| v.as_str()) {
         if let Some(name) = u
            .get("global_name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| u.get("username").and_then(|v| v.as_str()).filter(|s| !s.is_empty()))
         {
            if !users.iter().any(|(k, _)| k == id) {
               users.push((id.to_owned(), name.to_owned()));
            }
         }
      }
   }

   let mut raw_msgs = Vec::with_capacity(list.len());
   let mut needed_users = Vec::new();
   let mut needed_channels = Vec::new();
   let mut needed_roles = Vec::new();

   for m in &list {
      if let Some(a) = m.get("author") {
         push_user(&mut entities.users, a);
      }
      if let Some(mentions) = m.get("mentions").and_then(|v| v.as_array()) {
         for u in mentions {
            push_user(&mut entities.users, u);
         }
      }
      let ts = m
         .get("timestamp")
         .and_then(|v| v.as_str())
         .unwrap_or("")
         .chars()
         .take(10)
         .collect::<String>();
      let author = m
         .get("author")
         .and_then(|a| {
            a.get("global_name")
               .and_then(|v| v.as_str())
               .filter(|s| !s.is_empty())
               .or_else(|| a.get("username").and_then(|v| v.as_str()))
         })
         .unwrap_or("user")
         .to_owned();
      let mut text = strip_gif_urls(
         m.get("content")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
      );

      // Embeds (skip GIF embeds; keep title, description, url, static image/thumbnail as [media:N], fields)
      if let Some(embeds) = m.get("embeds").and_then(|v| v.as_array()) {
         for e in embeds.iter().take(2) {
            if e.get("type").and_then(|v| v.as_str()) == Some("gifv") {
               continue;
            }
            for k in ["title", "description", "url"] {
               if let Some(s) = e.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                  if k == "url" && is_gif_url(s) {
                     continue;
                  }
                  text.push(' ');
                  text.push_str(s);
               }
            }
            for media_key in ["image", "thumbnail"] {
               if let Some(obj) = e.get(media_key) {
                  if let Some(u) = obj
                     .get("proxy_url")
                     .and_then(|v| v.as_str())
                     .filter(|s| !s.is_empty())
                     .or_else(|| obj.get("url").and_then(|v| v.as_str()).filter(|s| !s.is_empty()))
                  {
                     let w = obj.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                     let h = obj.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                     if let Some(mid) = register_media_item(&mut entities.media, u, None, w, h, false) {
                        text.push_str(&format!(" [media:{mid}]"));
                     }
                  }
               }
            }
            if let Some(fields) = e.get("fields").and_then(|v| v.as_array()) {
               for f in fields.iter().take(5) {
                  let fnm = f.get("name").and_then(|v| v.as_str()).unwrap_or("");
                  let fval = f.get("value").and_then(|v| v.as_str()).unwrap_or("");
                  if !fnm.is_empty() || !fval.is_empty() {
                     text.push_str(&format!(" {fnm}: {fval}"));
                  }
               }
            }
         }
      }

      // Attachments (images and videos as compact [media:N] tokens; skip GIFs)
      if let Some(atts) = m.get("attachments").and_then(|v| v.as_array()) {
         for att in atts.iter().take(4) {
            let ct = att.get("content_type").and_then(|v| v.as_str()).unwrap_or("");
            let fname = att.get("filename").and_then(|v| v.as_str()).unwrap_or("");
            let furl = att.get("url").and_then(|v| v.as_str()).unwrap_or("");
            if ct == "image/gif" || fname.to_ascii_lowercase().ends_with(".gif") || is_gif_url(furl) {
               continue;
            }
            if !furl.is_empty() {
               let ext = url_path_ext(furl);
               let is_video = ct.starts_with("video/") || matches!(ext.as_str(), "mp4" | "mov" | "webm" | "mkv");
               let w = att.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
               let h = att.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
               let hint = (!fname.is_empty()).then_some(fname);
               if let Some(mid) = register_media_item(&mut entities.media, furl, hint, w, h, is_video) {
                  text.push_str(&format!(" [media:{mid}]"));
               } else if !fname.is_empty() {
                  text.push_str(&format!(" [{fname}]({furl})"));
               }
            }
         }
      }

      // Polls (question + options)
      if let Some(poll) = m.get("poll") {
         if let Some(q) = poll.get("question").and_then(|q| q.get("text")).and_then(|v| v.as_str()) {
            text.push_str(&format!(" [Poll: {q}]"));
         }
         if let Some(answers) = poll.get("answers").and_then(|v| v.as_array()) {
            let opts: Vec<&str> = answers
               .iter()
               .filter_map(|a| a.get("poll_media")?.get("text")?.as_str())
               .take(6)
               .collect();
            if !opts.is_empty() {
               text.push_str(&format!(" ({})", opts.join(" / ")));
            }
         }
      }

      // Forwarded messages (message_snapshots)
      if let Some(snaps) = m.get("message_snapshots").and_then(|v| v.as_array()) {
         for snap in snaps.iter().take(2) {
            if let Some(fc) = snap
               .get("message")
               .and_then(|inner| inner.get("content"))
               .and_then(|v| v.as_str())
               .filter(|s| !s.is_empty())
            {
               text.push_str(&format!(" [Forwarded: {fc}]"));
            }
         }
      }

      if !text.trim().is_empty() {
         let (uids, cids, rids) = collect_mention_ids(&text);
         for id in uids {
            if !entities.users.iter().any(|(k, _)| k == &id) && !needed_users.iter().any(|k| k == &id) {
               needed_users.push(id);
            }
         }
         for id in cids {
            if !needed_channels.iter().any(|k| k == &id) {
               needed_channels.push(id);
            }
         }
         for id in rids {
            if !needed_roles.iter().any(|k| k == &id) {
               needed_roles.push(id);
            }
         }
         raw_msgs.push((ts, author, text));
      }
   }

   for uid in needed_users.into_iter().take(25) {
      if let Some(name) = lookup_cached_user_name(&uid).await {
         entities.users.push((uid, name));
      }
   }
   for cid in needed_channels.into_iter().take(25) {
      if let Some((Some(name), _)) = lookup_cached_channel(&cid).await {
         entities.channels.push((cid, name));
      }
   }
   if !needed_roles.is_empty() {
      let guild_id = lookup_cached_channel(channel_id)
         .await
         .and_then(|(_, g)| g)
         .or_else(|| current_place().guild.map(|g| g.to_string()));
      if let Some(gid) = guild_id {
         if let Ok(r_resp) = discord::get(format!("/guilds/{gid}/roles")).await {
            if let Ok(serde_json::Value::Array(roles_list)) = serde_json::from_str(&r_resp.body) {
               for r in roles_list {
                  if let (Some(id), Some(name)) = (
                     r.get("id").and_then(|v| v.as_str()),
                     r.get("name").and_then(|v| v.as_str()),
                  ) {
                     entities.roles.push((id.to_owned(), name.to_owned()));
                  }
               }
            }
         }
      }
   }

   let now_ms = host::now();
   let now_secs = (now_ms / 1000) as i64;
   let offset_secs = i64::from(host::local_offset(now_ms).unwrap_or(0));
   let out = raw_msgs
      .into_iter()
      .map(|(ts, author, text)| {
         let clean = resolve_discord_syntax(
            &text,
            &entities.users,
            &entities.channels,
            &entities.roles,
            offset_secs,
            now_secs,
         );
         (ts, author, clean)
      })
      .collect();
   Ok((out, entities))
}

async fn lookup_cached_guild_name(id: &str) -> Option<String> {
   let padded = format!("{id:0>20}");
   let rows = stores::sql(
      "SELECT CAST(v AS TEXT) FROM guilds WHERE k = ? LIMIT 1".to_owned(),
      vec![padded],
   )
   .await
   .ok()?;
   let cell = rows.rows.first()?.first()?;
   let text = match cell {
      stores::Cell::Text(s) => s.as_str(),
      stores::Cell::Blob(b) => std::str::from_utf8(b).ok()?,
      _ => return None,
   };
   let val: serde_json::Value = serde_json::from_str(text).ok()?;
   val.get("properties")
      .and_then(|p| p.get("name"))
      .and_then(|v| v.as_str())
      .or_else(|| val.get("name").and_then(|v| v.as_str()))
      .filter(|s| !s.trim().is_empty())
      .map(str::to_owned)
}

async fn resolve_dm_label(channel_id: &str) -> Option<String> {
   let resp = discord::get(format!("/channels/{channel_id}")).await.ok()?;
   let val: serde_json::Value = serde_json::from_str(&resp.body).ok()?;
   if let Some(name) = val
      .get("name")
      .and_then(|v| v.as_str())
      .filter(|s| !s.trim().is_empty())
   {
      return Some(name.to_owned());
   }
   let names: Vec<String> = val
      .get("recipients")
      .and_then(|v| v.as_array())
      .map(|arr| {
         arr.iter()
            .filter_map(|u| {
               u.get("global_name")
                  .and_then(|v| v.as_str())
                  .filter(|s| !s.trim().is_empty())
                  .or_else(|| u.get("username").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
                  .map(str::to_owned)
            })
            .collect()
      })
      .unwrap_or_default();
   if names.len() == 1 {
      Some(format!("@{}", names[0]))
   } else if !names.is_empty() {
      Some(format!("DM · {}", names.join(", ")))
   } else {
      None
   }
}

async fn resolve_channel_context(channel_id: &str) -> (String, Option<String>, Option<String>) {
   let (cached_name, cached_guild) = lookup_cached_channel(channel_id).await.unwrap_or((None, None));
   let guild_id = cached_guild.or_else(|| {
      let place = current_place();
      if place.channel.map(|c| c.to_string()).as_deref() == Some(channel_id) {
         place.guild.map(|g| g.to_string())
      } else {
         None
      }
   });
   let guild_name = match guild_id.as_deref() {
      Some(gid) => lookup_cached_guild_name(gid).await,
      None => None,
   };
   let channel_name = match cached_name {
      Some(n) => n,
      None if guild_id.is_none() => resolve_dm_label(channel_id)
         .await
         .unwrap_or_else(|| format!("DM {channel_id}")),
      None => channel_id.to_owned(),
   };
   (channel_name, guild_id, guild_name)
}

fn next_digest_gen() -> u64 {
   DIGEST_GEN.with_borrow_mut(|g| {
      *g = g.wrapping_add(1).max(1);
      *g
   })
}

fn format_elapsed(ms: u64) -> String {
   let secs = ms / 1000;
   format!("{}:{:02}", secs / 60, secs % 60)
}

fn smooth_digest_progress(elapsed_ms: u64) -> f32 {
   let secs = (elapsed_ms as f32) / 1000.0;
   (0.12 + 0.80 * (secs / (secs + 22.0))).clamp(0.12, 0.92)
}

fn load_dismissed_digest_ids() -> Vec<String> {
   storage::get("dismissed_digest_ids")
      .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
      .unwrap_or_default()
}

fn record_dismissed_digest_id(task_id: &str) {
   if task_id.is_empty() {
      return;
   }
   let mut list = load_dismissed_digest_ids();
   if !list.iter().any(|x| x == task_id) {
      list.push(task_id.to_owned());
      if list.len() > 60 {
         let drop_n = list.len() - 60;
         list.drain(..drop_n);
      }
      if let Ok(json) = serde_json::to_string(&list) {
         let _ = storage::set("dismissed_digest_ids", &json);
      }
   }
}

fn invalidate_channel_decoration(channel_id: &str) {
   if let Ok(cid) = channel_id.parse::<u64>() {
      CHANNEL_DECORATOR.with_borrow(|d| {
         if let Some(dec) = d.as_ref() {
            dec.invalidate(Some(cid));
         }
      });
   }
}

fn spinner_glyph_frames() -> Glyph {
   let mut svgs = Vec::with_capacity(8);
   for step in 0..8 {
      let angle = step * 45;
      svgs.push(format!(
         "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' width='14' height='14'>\
          <g transform='rotate({angle} 8 8)'>\
          <circle cx='8' cy='8' r='5.5' fill='none' stroke='currentColor' stroke-opacity='0.25' stroke-width='2'/>\
          <path d='M8 2.5 A5.5 5.5 0 0 1 13.5 8' fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round'/>\
          </g></svg>"
      ));
   }
   Glyph {
      art: GlyphArt::Frames(Frames { svgs, frame_ms: 110 }),
      color: Some(0xFF5865F2),
      uri: None,
   }
}

fn ready_glyph() -> Glyph {
   Glyph {
      art: GlyphArt::Svg(
         "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' width='14' height='14'>\
          <circle cx='8' cy='8' r='6.5' fill='currentColor'/>\
          <path d='M5 8.2 L7.1 10.3 L11.2 5.8' fill='none' stroke='#ffffff' stroke-width='1.8' stroke-linecap='round' stroke-linejoin='round'/>\
          </svg>"
            .to_owned(),
      ),
      color: Some(0xFF23A55A),
      uri: None,
   }
}

fn error_glyph() -> Glyph {
   Glyph {
      art: GlyphArt::Svg(
         "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' width='14' height='14'>\
          <circle cx='8' cy='8' r='6.5' fill='currentColor'/>\
          <path d='M8 4.6 V8.6' fill='none' stroke='#ffffff' stroke-width='1.8' stroke-linecap='round'/>\
          <circle cx='8' cy='11.2' r='1' fill='#ffffff'/>\
          </svg>"
            .to_owned(),
      ),
      color: Some(0xFFF23F43),
      uri: None,
   }
}

fn render_channel_decoration(channel_id: Snowflake) -> Option<Rendered> {
   let cid = channel_id.to_string();
   DIGESTS.with_borrow(|list| {
      let item = list.iter().find(|d| d.channel_id == cid)?;
      let glyph = match item.status {
         DigestStatus::Fetching | DigestStatus::Running => spinner_glyph_frames(),
         DigestStatus::Ready if item.unseen => ready_glyph(),
         DigestStatus::Error => error_glyph(),
         DigestStatus::Ready => return None,
      };
      Some(Rendered {
         pieces: vec![Piece {
            text: String::new(),
            color: None,
            icons: vec![glyph],
         }],
         tint: None,
      })
   })
}

fn refresh_digest_ui() {
   let ui = t();
   let ds = dt();
   let now = host::now();
   let current_ch = current_place().channel.map(|c| c.to_string());

   // 1. Update HeaderActions button for the currently viewed channel
   HEADER_DIGEST.with_borrow(|slot| {
      if let Some(hdr) = slot.as_ref() {
         let (label, icon_name, active) = match current_ch.as_deref() {
            Some(cid) => DIGESTS.with_borrow(|list| {
               match list.iter().find(|d| d.channel_id == cid) {
                  Some(d) if d.is_active() => (ds.generating, "Sparkles", true),
                  Some(d) if d.status == DigestStatus::Ready && d.unseen => (ds.ready, "ListBullets", true),
                  Some(d) if d.status == DigestStatus::Error => (ds.failed, "ListBullets", true),
                  _ => (ui.menu_channel_digest, "ListBullets", false),
               }
            }),
            None => (ui.menu_channel_digest, "ListBullets", false),
         };
         let _ = hdr.button.update(&Component::Button(Button {
            label: label.to_owned(),
            icon: Some(Icon::Mana(icon_name.to_owned())),
            style: ButtonStyle::Icon,
            active,
            disabled: false,
         }));
      }
   });

   // 2. Update persistent UserPanel (visible across all channels/servers)
   let panel_spec: Option<(String, Panel)> = DIGESTS.with_borrow(|list| {
      let visible: Vec<&ChannelDigest> = list.iter().filter(|d| d.is_panel_visible()).collect();
      if visible.is_empty() {
         return None;
      }
      // Prioritize currently viewed channel, then most recent running, then unseen ready, then error.
      let focal = current_ch
         .as_deref()
         .and_then(|cid| visible.iter().copied().find(|d| d.channel_id == cid))
         .or_else(|| {
            visible
               .iter()
               .copied()
               .filter(|d| d.is_active())
               .max_by_key(|d| d.updated_at)
         })
         .or_else(|| {
            visible
               .iter()
               .copied()
               .filter(|d| d.status == DigestStatus::Ready && d.unseen)
               .max_by_key(|d| d.updated_at)
         })
         .or_else(|| visible.iter().copied().max_by_key(|d| d.updated_at))?;

      let other_count = visible.len().saturating_sub(1);
      let title = match focal.status {
         DigestStatus::Fetching => ds.fetching.to_owned(),
         DigestStatus::Running if focal.reconnecting => ds.reconnecting.to_owned(),
         DigestStatus::Running => ds.generating.to_owned(),
         DigestStatus::Ready => ds.ready.to_owned(),
         DigestStatus::Error => ds.failed.to_owned(),
      };
      let mut subtitle = focal.location_label();
      if other_count > 0 {
         subtitle.push_str(&format!(" (+{other_count} {})", ds.more_suffix));
      }
      let elapsed = now.saturating_sub(focal.started_at);
      let progress = match focal.status {
         DigestStatus::Fetching => Some(PanelProgress {
            value: 0.08,
            start: format_elapsed(elapsed),
            end: "...".to_owned(),
         }),
         DigestStatus::Running => Some(PanelProgress {
            value: smooth_digest_progress(elapsed),
            start: format_elapsed(elapsed),
            end: "IA".to_owned(),
         }),
         DigestStatus::Ready => {
            let dur = focal.updated_at.saturating_sub(focal.started_at);
            Some(PanelProgress {
               value: 1.0,
               start: format_elapsed(dur),
               end: "OK".to_owned(),
            })
         },
         DigestStatus::Error => None,
      };

      let mut buttons = Vec::new();
      match focal.status {
         DigestStatus::Fetching | DigestStatus::Running => {
            buttons.push(PanelButton {
               tag: Hook::PanelOpenPrimary.into(),
               label: ds.btn_open.to_owned(),
               icon: None,
               active: false,
            });
            buttons.push(PanelButton {
               tag: Hook::PanelCancelPrimary.into(),
               label: ui.btn_cancel.to_owned(),
               icon: None,
               active: false,
            });
         },
         DigestStatus::Ready => {
            buttons.push(PanelButton {
               tag: Hook::PanelOpenPrimary.into(),
               label: ds.btn_open.to_owned(),
               icon: None,
               active: true,
            });
            buttons.push(PanelButton {
               tag: Hook::PanelDismissPrimary.into(),
               label: ds.btn_dismiss.to_owned(),
               icon: None,
               active: false,
            });
         },
         DigestStatus::Error => {
            buttons.push(PanelButton {
               tag: Hook::PanelRetryPrimary.into(),
               label: ds.btn_retry.to_owned(),
               icon: None,
               active: true,
            });
            buttons.push(PanelButton {
               tag: Hook::PanelDismissPrimary.into(),
               label: ds.btn_dismiss.to_owned(),
               icon: None,
               active: false,
            });
         },
      }
      if other_count > 0 {
         buttons.push(PanelButton {
            tag: Hook::PanelOpenCenter.into(),
            label: format!("{} ({})", ds.btn_all_digests, visible.len()),
            icon: None,
            active: false,
         });
      }

      Some((
         focal.channel_id.clone(),
         Panel {
            image: None,
            title,
            subtitle,
            progress,
            buttons,
         },
      ))
   });

   PANEL_PRIMARY_CHANNEL.with_borrow_mut(|slot| {
      *slot = panel_spec.as_ref().map(|(cid, _)| cid.clone());
   });
   USER_PANEL.with_borrow(|slot| {
      if let Some(up) = slot.as_ref() {
         up.update(panel_spec.as_ref().map(|(_, p)| p));
      }
   });

   // 3. Update live StatusModal if open
   STATUS_MODAL.with_borrow(|slot| {
      if let Some(st) = slot.as_ref() {
         DIGESTS.with_borrow(|list| {
            if let Some(d) = list.iter().find(|x| x.channel_id == st.channel_id) {
               let elapsed = now.saturating_sub(d.started_at);
               let msg = match d.status {
                  DigestStatus::Fetching => format!("{} ({})", ds.fetching, format_elapsed(elapsed)),
                  DigestStatus::Running if d.reconnecting => {
                     format!("{} ({})", ds.reconnecting, format_elapsed(elapsed))
                  },
                  DigestStatus::Running => format!("{} ({})", ds.generating, format_elapsed(elapsed)),
                  DigestStatus::Ready => ds.ready.to_owned(),
                  DigestStatus::Error => d.error.clone().unwrap_or_else(|| ds.failed.to_owned()),
               };
               let _ = st.status_node.update(&Component::Text(Text {
                  value: msg,
                  style: TextStyle::Body,
                  color: None,
               }));
               if let Some(pnode) = st.progress_node.as_ref() {
                  let val = match d.status {
                     DigestStatus::Fetching => 0.08,
                     DigestStatus::Running => smooth_digest_progress(elapsed),
                     DigestStatus::Ready => 1.0,
                     DigestStatus::Error => 0.0,
                  };
                  let _ = pnode.update_progress(&Progress {
                     value: val,
                     label: ds.generating.to_owned(),
                  });
               }
            }
         });
      }
   });
}

async fn fetch_channel_media_catalog(channel_id: &str, limit: usize) -> Vec<MediaItem> {
   let Ok(resp) = discord::get(format!("/channels/{channel_id}/messages?limit={limit}")).await else {
      return Vec::new();
   };
   let Ok(list) = serde_json::from_str::<Vec<serde_json::Value>>(&resp.body) else {
      return Vec::new();
   };
   let mut media = Vec::new();
   for m in &list {
      if let Some(embeds) = m.get("embeds").and_then(|v| v.as_array()) {
         for e in embeds {
            if e.get("type").and_then(|v| v.as_str()) == Some("gifv") {
               continue;
            }
            for media_key in ["image", "thumbnail"] {
               if let Some(obj) = e.get(media_key) {
                  if let Some(u) = obj
                     .get("proxy_url")
                     .and_then(|v| v.as_str())
                     .filter(|s| !s.is_empty())
                     .or_else(|| obj.get("url").and_then(|v| v.as_str()).filter(|s| !s.is_empty()))
                  {
                     let w = obj.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                     let h = obj.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                     let _ = register_media_item(&mut media, u, None, w, h, false);
                  }
               }
            }
         }
      }
      if let Some(atts) = m.get("attachments").and_then(|v| v.as_array()) {
         for att in atts {
            let ct = att.get("content_type").and_then(|v| v.as_str()).unwrap_or("");
            let fname = att.get("filename").and_then(|v| v.as_str()).unwrap_or("");
            let furl = att.get("url").and_then(|v| v.as_str()).unwrap_or("");
            if ct == "image/gif" || fname.to_ascii_lowercase().ends_with(".gif") || furl.is_empty() {
               continue;
            }
            let ext = url_path_ext(furl);
            let is_video = ct.starts_with("video/") || matches!(ext.as_str(), "mp4" | "mov" | "webm" | "mkv");
            let w = att.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let h = att.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let hint = (!fname.is_empty()).then_some(fname);
            let _ = register_media_item(&mut media, furl, hint, w, h, is_video);
         }
      }
   }
   media
}

async fn open_channel_digest_report(channel_id: &str) {
   let snapshot = DIGESTS.with_borrow_mut(|list| {
      let item = list.iter_mut().find(|d| d.channel_id == channel_id)?;
      if item.status != DigestStatus::Ready {
         return None;
      }
      item.unseen = false;
      let title = item.location_label();
      let prov = item.provider.as_deref().unwrap_or("AI");
      let sub = if item.message_count > 0 {
         format!("{prov} · {} msgs", item.message_count)
      } else {
         prov.to_owned()
      };
      let body = item.result.clone().unwrap_or_default();
      let entities = item.entities.clone();
      Some((title, sub, body, entities))
   });

   if let Some((title, sub, body, mut entities)) = snapshot {
      // Lazily recover real image dimensions for older persisted digests saved without `entities`.
      if entities.media.is_empty()
         && (body.contains("cdn.discordapp.com")
            || body.contains("media.discordapp.net")
            || body.contains("images-ext-"))
      {
         let recovered = fetch_channel_media_catalog(channel_id, Options::load().digest_limit).await;
         if !recovered.is_empty() {
            entities.media = recovered.clone();
            DIGESTS.with_borrow_mut(|list| {
               if let Some(item) = list.iter_mut().find(|d| d.channel_id == channel_id) {
                  item.entities.media = recovered;
               }
            });
         }
      }
      STATUS_MODAL.with_borrow_mut(|slot| *slot = None);
      CENTER_MODAL.with_borrow_mut(|slot| *slot = None);
      invalidate_channel_decoration(channel_id);
      refresh_digest_ui();
      open_report_dialog(title, sub, body, &entities, Some(channel_id.to_owned()));
   }
}

fn open_digest_status_dialog(channel_id: &str) {
   let ui = t();
   let ds = dt();
   let now = host::now();

   let snapshot = DIGESTS.with_borrow(|list| {
      let d = list.iter().find(|x| x.channel_id == channel_id)?;
      Some((
         d.location_label(),
         d.status,
         d.started_at,
         d.reconnecting,
         d.error.clone(),
      ))
   });
   let Some((location, status, started_at, reconnecting, error)) = snapshot else {
      return;
   };
   if status == DigestStatus::Ready {
      return;
   }

   let Ok(root) = Node::create(
      Hook::StatusDialog.into(),
      &Component::Column(Stack {
         gap: Space::Sm,
         align: Align::Stretch,
         wrap: false,
      }),
   ) else {
      return;
   };

   let elapsed = now.saturating_sub(started_at);
   let status_text = match status {
      DigestStatus::Fetching => format!("{} ({})", ds.fetching, format_elapsed(elapsed)),
      DigestStatus::Running if reconnecting => format!("{} ({})", ds.reconnecting, format_elapsed(elapsed)),
      DigestStatus::Running => format!("{} ({})", ds.generating, format_elapsed(elapsed)),
      DigestStatus::Error => error.unwrap_or_else(|| ds.failed.to_owned()),
      DigestStatus::Ready => ds.ready.to_owned(),
   };
   let Ok(status_node) = Node::create(
      Hook::StatusDialog.into(),
      &Component::Text(Text {
         value: status_text,
         style: TextStyle::Body,
         color: None,
      }),
   ) else {
      return;
   };
   root.insert(&status_node, None);

   let mut progress_node = None;
   if matches!(status, DigestStatus::Fetching | DigestStatus::Running) {
      let initial_val = if status == DigestStatus::Fetching {
         0.08
      } else {
         smooth_digest_progress(elapsed)
      };
      if let Ok(p) = Node::create_progress(
         Hook::StatusDialog.into(),
         &Progress {
            value: initial_val,
            label: ds.generating.to_owned(),
         },
      ) {
         root.insert(&p, None);
         progress_node = Some(p);
      }
      if let Ok(hint) = Node::create(
         Hook::StatusDialog.into(),
         &Component::Text(Text {
            value: ds.status_running_hint.to_owned(),
            style: TextStyle::Muted,
            color: None,
         }),
      ) {
         root.insert(&hint, None);
      }
   }

   let Ok(footer) = Node::create(
      Hook::StatusDialog.into(),
      &Component::Row(Stack {
         gap: Space::Sm,
         align: Align::Center,
         wrap: false,
      }),
   ) else {
      return;
   };
   if matches!(status, DigestStatus::Fetching | DigestStatus::Running) {
      if let Ok(cancel_btn) = Node::create(
         Hook::StatusCancel.into(),
         &Component::Button(Button {
            label: ui.btn_cancel.to_owned(),
            icon: None,
            style: ButtonStyle::Danger,
            active: false,
            disabled: false,
         }),
      ) {
         footer.insert(&cancel_btn, None);
      }
      if let Ok(close_btn) = Node::create(
         Hook::StatusClose.into(),
         &Component::Button(Button {
            label: ui.btn_close.to_owned(),
            icon: None,
            style: ButtonStyle::Primary,
            active: false,
            disabled: false,
         }),
      ) {
         footer.insert(&close_btn, None);
      }
   } else {
      if let Ok(dismiss_btn) = Node::create(
         Hook::StatusDismiss.into(),
         &Component::Button(Button {
            label: ds.btn_dismiss.to_owned(),
            icon: None,
            style: ButtonStyle::Secondary,
            active: false,
            disabled: false,
         }),
      ) {
         footer.insert(&dismiss_btn, None);
      }
      if let Ok(retry_btn) = Node::create(
         Hook::StatusRetry.into(),
         &Component::Button(Button {
            label: ds.btn_retry.to_owned(),
            icon: None,
            style: ButtonStyle::Primary,
            active: false,
            disabled: false,
         }),
      ) {
         footer.insert(&retry_btn, None);
      }
   }

   CENTER_MODAL.with_borrow_mut(|slot| *slot = None);
   if let Ok(mounted) = open_dialog(
      &Dialog {
         title: location,
         subtitle: Some(ds.status_dialog_sub.to_owned()),
         size: DialogSize::Small,
      },
      &root,
      Some(&footer),
   ) {
      STATUS_MODAL.with_borrow_mut(|slot| {
         *slot = Some(StatusModalState {
            _mounted: mounted,
            channel_id: channel_id.to_owned(),
            status_node,
            progress_node,
         });
      });
   }
}

fn open_digest_center_dialog() {
   let ui = t();
   let ds = dt();
   let now = host::now();

   let Ok(root) = Node::create(
      Hook::CenterDialog.into(),
      &Component::Column(Stack {
         gap: Space::Sm,
         align: Align::Stretch,
         wrap: false,
      }),
   ) else {
      return;
   };

   let mut actions: Vec<CenterActionKind> = Vec::new();
   let items: Vec<(String, String, DigestStatus, u64, bool, Option<String>, Option<String>)> =
      DIGESTS.with_borrow(|list| {
         let mut sorted: Vec<&ChannelDigest> = list.iter().collect();
         sorted.sort_by_key(|d| std::cmp::Reverse(d.updated_at));
         sorted
            .into_iter()
            .take(15)
            .map(|d| {
               (
                  d.channel_id.clone(),
                  d.location_label(),
                  d.status,
                  d.started_at,
                  d.reconnecting,
                  d.provider.clone(),
                  d.error.clone(),
               )
            })
            .collect()
      });

   if items.is_empty() {
      if let Ok(empty) = Node::create(
         Hook::CenterDialog.into(),
         &Component::Text(Text {
            value: ds.center_empty.to_owned(),
            style: TextStyle::Muted,
            color: None,
         }),
      ) {
         root.insert(&empty, None);
      }
   } else {
      for (idx, (cid, loc, status, started_at, reconnecting, provider, err)) in items.into_iter().enumerate() {
         if idx > 0 {
            if let Ok(div) = Node::create(Hook::CenterDialog.into(), &Component::Divider) {
               root.insert(&div, None);
            }
         }
         if let Ok(title_node) = Node::create(
            Hook::CenterDialog.into(),
            &Component::Text(Text {
               value: loc,
               style: TextStyle::Heading,
               color: None,
            }),
         ) {
            root.insert(&title_node, None);
         }
         let elapsed = now.saturating_sub(started_at);
         let detail = match status {
            DigestStatus::Fetching => format!("{} ({})", ds.fetching, format_elapsed(elapsed)),
            DigestStatus::Running if reconnecting => {
               format!("{} ({})", ds.reconnecting, format_elapsed(elapsed))
            },
            DigestStatus::Running => format!("{} ({})", ds.generating, format_elapsed(elapsed)),
            DigestStatus::Ready => match provider {
               Some(p) => format!("{} · {p}", ds.ready),
               None => ds.ready.to_owned(),
            },
            DigestStatus::Error => err.unwrap_or_else(|| ds.failed.to_owned()),
         };
         if let Ok(det_node) = Node::create(
            Hook::CenterDialog.into(),
            &Component::Text(Text {
               value: detail,
               style: TextStyle::Muted,
               color: None,
            }),
         ) {
            root.insert(&det_node, None);
         }

         if let Ok(row) = Node::create(
            Hook::CenterDialog.into(),
            &Component::Row(Stack {
               gap: Space::Sm,
               align: Align::Center,
               wrap: true,
            }),
         ) {
            let mut add_btn = |label: &str, style: ButtonStyle, kind: CenterActionKind| {
               if actions.len() >= 250 {
                  return;
               }
               let act_idx = actions.len() as u16;
               actions.push(kind);
               if let Ok(b) = Node::create(
                  Hook::CenterAction(act_idx).into(),
                  &Component::Button(Button {
                     label: label.to_owned(),
                     icon: None,
                     style,
                     active: false,
                     disabled: false,
                  }),
               ) {
                  row.insert(&b, None);
               }
            };

            match status {
               DigestStatus::Fetching | DigestStatus::Running => {
                  add_btn(ds.btn_open, ButtonStyle::Secondary, CenterActionKind::Open(cid.clone()));
                  add_btn(ui.btn_cancel, ButtonStyle::Danger, CenterActionKind::Cancel(cid));
               },
               DigestStatus::Ready => {
                  add_btn(ds.btn_open, ButtonStyle::Primary, CenterActionKind::Open(cid.clone()));
                  add_btn(ds.btn_dismiss, ButtonStyle::Ghost, CenterActionKind::Dismiss(cid));
               },
               DigestStatus::Error => {
                  add_btn(ds.btn_retry, ButtonStyle::Primary, CenterActionKind::Retry(cid.clone()));
                  add_btn(ds.btn_dismiss, ButtonStyle::Ghost, CenterActionKind::Dismiss(cid));
               },
            }
            root.insert(&row, None);
         }
      }
   }

   let Ok(footer) = Node::create(
      Hook::CenterDialog.into(),
      &Component::Row(Stack {
         gap: Space::Sm,
         align: Align::Center,
         wrap: false,
      }),
   ) else {
      return;
   };
   if let Ok(close_btn) = Node::create(
      Hook::CenterClose.into(),
      &Component::Button(Button {
         label: ui.btn_close.to_owned(),
         icon: None,
         style: ButtonStyle::Primary,
         active: false,
         disabled: false,
      }),
   ) {
      footer.insert(&close_btn, None);
   }

   if let Ok(mounted) = open_dialog(
      &Dialog {
         title: ds.center_title.to_owned(),
         subtitle: Some(ds.center_sub.to_owned()),
         size: DialogSize::Medium,
      },
      &root,
      Some(&footer),
   ) {
      CENTER_MODAL.with_borrow_mut(|slot| {
         *slot = Some(CenterModalState {
            _mounted: mounted,
            actions,
         });
      });
   }
}

async fn start_channel_digest(channel_id: String) {
   let ui = t();
   let ds = dt();
   let lang = active_language();
   let opts = Options::load();
   if is_channel_blocked(&channel_id, &opts.blocked_digest_channels) {
      toast(ui.err_channel_blocked);
      return;
   }

   // Synchronous duplicate-prevention guard BEFORE any `.await`.
   let already_active = DIGESTS.with_borrow(|list| {
      list.iter()
         .any(|d| d.channel_id == channel_id && d.is_active())
   });
   if already_active {
      toast(ds.already_running);
      open_digest_status_dialog(&channel_id);
      return;
   }

   let now = host::now();
   let seq = next_digest_gen();
   DIGESTS.with_borrow_mut(|list| {
      list.retain(|d| d.channel_id != channel_id);
      list.push(ChannelDigest {
         channel_id: channel_id.clone(),
         channel_name: channel_id.clone(),
         guild_id: None,
         guild_name: None,
         task_id: None,
         status: DigestStatus::Fetching,
         started_at: now,
         updated_at: now,
         message_count: 0,
         provider: None,
         result: None,
         error: None,
         entities: ResolvedEntities::default(),
         unseen: false,
         reconnecting: false,
         offline_since: None,
         generation: seq,
      });
      if list.len() > MAX_DIGESTS {
         if let Some(pos) = list.iter().position(|d| !d.is_active()) {
            list.remove(pos);
         }
      }
   });
   invalidate_channel_decoration(&channel_id);
   refresh_digest_ui();

   let (channel_name, guild_id, guild_name) = resolve_channel_context(&channel_id).await;
   let still_valid = DIGESTS.with_borrow_mut(|list| {
      let Some(item) = list.iter_mut().find(|d| d.channel_id == channel_id && d.generation == seq) else {
         return false;
      };
      item.channel_name = channel_name.clone();
      item.guild_id = guild_id.clone();
      item.guild_name = guild_name.clone();
      item.updated_at = host::now();
      true
   });
   if !still_valid {
      return;
   }
   refresh_digest_ui();

   let fetched = fetch_channel_messages(&channel_id, opts.digest_limit).await;
   let (msgs, entities) = match fetched {
      Ok(pair) => pair,
      Err(err) => {
         DIGESTS.with_borrow_mut(|list| {
            if let Some(item) = list.iter_mut().find(|d| d.channel_id == channel_id && d.generation == seq) {
               item.status = DigestStatus::Error;
               item.error = Some(err.clone());
               item.updated_at = host::now();
            }
         });
         invalidate_channel_decoration(&channel_id);
         refresh_digest_ui();
         return;
      },
   };

   let mut transcript = String::new();
   let mut kept = 0usize;
   for (date, author, text) in &msgs {
      let trimmed = text.trim();
      if trimmed.is_empty() {
         continue;
      }
      let line = format!("[{date}] {author}: {}\n", truncate_utf8(trimmed, 2_000));
      if transcript.len() + line.len() > 120_000 {
         break;
      }
      transcript.push_str(&line);
      kept += 1;
   }
   if kept == 0 {
      DIGESTS.with_borrow_mut(|list| {
         if let Some(item) = list.iter_mut().find(|d| d.channel_id == channel_id && d.generation == seq) {
            item.status = DigestStatus::Error;
            item.error = Some(ui.err_no_messages.to_owned());
            item.updated_at = host::now();
         }
      });
      invalidate_channel_decoration(&channel_id);
      refresh_digest_ui();
      return;
   }

   // Abort before submitting to bridge if user cancelled while fetching messages.
   let still_valid = DIGESTS.with_borrow(|list| {
      list.iter()
         .any(|d| d.channel_id == channel_id && d.generation == seq)
   });
   if !still_valid {
      return;
   }

   let prompt = build_channel_digest_prompt(lang);
   let payload = serde_json::json!({
      "kind": "channel_digest",
      "show_note": false,
      "message_id": "",
      "channel_id": channel_id,
      "channel_name": channel_name,
      "guild_id": guild_id,
      "guild_name": guild_name,
      "message_count": kept,
      "entities": entities.to_json(),
      "prompt": prompt,
      "original_content": transcript,
      "provider": opts.ai_provider.trim(),
      "default_model": opts.ai_model.trim(),
      "custom_bin": opts.ai_custom_bin.trim(),
      "custom_args": opts.ai_custom_args,
      "exec_mode": opts.ai_exec_mode.trim(),
   });

   match bridge_request(http::Method::Post, "/discord/ai-tasks", Some(&payload.to_string())).await {
      Ok(raw) => {
         let parsed = serde_json::from_str::<serde_json::Value>(&raw).ok();
         let task_id = parsed
            .as_ref()
            .and_then(|v| v.get("task"))
            .and_then(|t| t.get("id"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
         let Some(tid) = task_id else {
            DIGESTS.with_borrow_mut(|list| {
               if let Some(item) = list.iter_mut().find(|d| d.channel_id == channel_id && d.generation == seq) {
                  item.status = DigestStatus::Error;
                  item.error = Some("Missing task id from bridge".to_owned());
                  item.updated_at = host::now();
               }
            });
            invalidate_channel_decoration(&channel_id);
            refresh_digest_ui();
            return;
         };

         // If user cancelled during the POST flight, cancel the remote task immediately.
         let still_valid = DIGESTS.with_borrow_mut(|list| {
            let Some(item) = list.iter_mut().find(|d| d.channel_id == channel_id && d.generation == seq) else {
               return false;
            };
            item.task_id = Some(tid.clone());
            item.status = DigestStatus::Running;
            item.message_count = kept;
            item.entities = entities;
            item.updated_at = host::now();
            true
         });
         if !still_valid {
            let _ = bridge_request(
               http::Method::Post,
               &format!("/discord/ai-tasks/{}/cancel", url_encode(&tid)),
               None,
            )
            .await;
            return;
         }
         invalidate_channel_decoration(&channel_id);
         refresh_digest_ui();
      },
      Err(err) => {
         DIGESTS.with_borrow_mut(|list| {
            if let Some(item) = list.iter_mut().find(|d| d.channel_id == channel_id && d.generation == seq) {
               item.status = DigestStatus::Error;
               item.error = Some(err.clone());
               item.updated_at = host::now();
            }
         });
         invalidate_channel_decoration(&channel_id);
         refresh_digest_ui();
         toast(truncate_utf8(&format!("{}: {err}", ds.failed), 140));
      },
   }
}

async fn handle_channel_digest_trigger(channel_id: String) {
   let existing = DIGESTS.with_borrow(|list| {
      list.iter()
         .find(|d| d.channel_id == channel_id)
         .map(|d| d.status)
   });
   match existing {
      Some(DigestStatus::Fetching | DigestStatus::Running) => {
         open_digest_status_dialog(&channel_id);
      },
      Some(DigestStatus::Ready) => {
         open_channel_digest_report(&channel_id).await;
      },
      Some(DigestStatus::Error) => {
         open_digest_status_dialog(&channel_id);
      },
      None => {
         start_channel_digest(channel_id).await;
      },
   }
}

async fn cancel_channel_digest(channel_id: &str) {
   let task_id = DIGESTS.with_borrow_mut(|list| {
      let pos = list.iter().position(|d| d.channel_id == channel_id)?;
      let removed = list.remove(pos);
      removed.task_id
   });
   STATUS_MODAL.with_borrow_mut(|slot| {
      if slot.as_ref().is_some_and(|s| s.channel_id == channel_id) {
         *slot = None;
      }
   });
   invalidate_channel_decoration(channel_id);
   refresh_digest_ui();
   if let Some(tid) = task_id {
      record_dismissed_digest_id(&tid);
      let _ = bridge_request(
         http::Method::Post,
         &format!("/discord/ai-tasks/{}/cancel", url_encode(&tid)),
         None,
      )
      .await;
   }
   toast(dt().cancelled);
}

fn dismiss_channel_digest(channel_id: &str) {
   let task_id = DIGESTS.with_borrow_mut(|list| {
      let pos = list.iter().position(|d| d.channel_id == channel_id)?;
      let removed = list.remove(pos);
      removed.task_id
   });
   if let Some(tid) = task_id {
      record_dismissed_digest_id(&tid);
   }
   STATUS_MODAL.with_borrow_mut(|slot| {
      if slot.as_ref().is_some_and(|s| s.channel_id == channel_id) {
         *slot = None;
      }
   });
   invalidate_channel_decoration(channel_id);
   refresh_digest_ui();
}

async fn sync_digests_from_bridge() -> bool {
   let Ok(raw) = bridge_request(
      http::Method::Get,
      "/discord/ai-tasks?kind=channel_digest&limit=30",
      None,
   )
   .await
   else {
      return false;
   };
   let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
      return false;
   };
   let Some(tasks) = val.get("tasks").and_then(|v| v.as_array()) else {
      return true;
   };

   let dismissed = load_dismissed_digest_ids();
   let mut invalidated = Vec::new();

   // Tasks come newest-first from the bridge; keep the latest non-dismissed task per channel.
   for task in tasks {
      let tid = task.get("id").and_then(|v| v.as_str()).unwrap_or("");
      let cid = task.get("channel_id").and_then(|v| v.as_str()).unwrap_or("");
      let status_str = task.get("status").and_then(|v| v.as_str()).unwrap_or("");
      if tid.is_empty() || cid.is_empty() || status_str == "cancelled" {
         continue;
      }
      if dismissed.iter().any(|x| x == tid) {
         continue;
      }
      let already_has_channel = DIGESTS.with_borrow(|list| list.iter().any(|d| d.channel_id == cid));
      if already_has_channel {
         continue;
      }
      let status = match status_str {
         "running" => DigestStatus::Running,
         "done" => DigestStatus::Ready,
         "error" => DigestStatus::Error,
         _ => continue,
      };
      let cname = task
         .get("channel_name")
         .and_then(|v| v.as_str())
         .filter(|s| !s.is_empty())
         .unwrap_or(cid)
         .to_owned();
      let gid = task.get("guild_id").and_then(|v| v.as_str()).map(str::to_owned);
      let gname = task.get("guild_name").and_then(|v| v.as_str()).map(str::to_owned);
      let created_at = task.get("created_at").and_then(|v| v.as_u64()).unwrap_or_else(host::now);
      let updated_at = task.get("updated_at").and_then(|v| v.as_u64()).unwrap_or(created_at);
      let msg_count = task.get("message_count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
      let provider = task.get("provider").and_then(|v| v.as_str()).map(str::to_owned);
      let result = task.get("result").and_then(|v| v.as_str()).map(str::to_owned);
      let error = task.get("error").and_then(|v| v.as_str()).map(str::to_owned);
      let entities = task
         .get("entities")
         .map(ResolvedEntities::from_json)
         .unwrap_or_default();

      let seq = next_digest_gen();
      DIGESTS.with_borrow_mut(|list| {
         list.push(ChannelDigest {
            channel_id: cid.to_owned(),
            channel_name: cname,
            guild_id: gid,
            guild_name: gname,
            task_id: Some(tid.to_owned()),
            status,
            started_at: created_at,
            updated_at,
            message_count: msg_count,
            provider,
            result,
            error,
            entities,
            unseen: status == DigestStatus::Ready,
            reconnecting: false,
            offline_since: None,
            generation: seq,
         });
      });
      invalidated.push(cid.to_owned());
   }

   for cid in invalidated {
      invalidate_channel_decoration(&cid);
   }
   refresh_digest_ui();
   true
}

async fn poll_digests_tick() {
   let synced = DIGEST_SYNCED.with_borrow(|b| *b);
   if !synced {
      if sync_digests_from_bridge().await {
         DIGEST_SYNCED.with_borrow_mut(|b| *b = true);
      }
   }

   let now = host::now();
   let cur_ch = current_place().channel;
   let place_changed = LAST_PLACE_CHANNEL.with_borrow_mut(|slot| {
      if *slot != cur_ch {
         *slot = cur_ch;
         true
      } else {
         false
      }
   });

   let running: Vec<(String, String, u64, u64)> = DIGESTS.with_borrow(|list| {
      list.iter()
         .filter(|d| d.status == DigestStatus::Running)
         .filter_map(|d| Some((d.channel_id.clone(), d.task_id.clone()?, d.generation, d.started_at)))
         .collect()
   });

   let ds = dt();
   let mut needs_ui_refresh = place_changed || !running.is_empty();
   let mut auto_open_channel: Option<String> = None;

   for (cid, tid, seq, started_at) in running {
      if now.saturating_sub(started_at) > DIGEST_HARD_TIMEOUT_MS {
         let _ = bridge_request(
            http::Method::Post,
            &format!("/discord/ai-tasks/{}/cancel", url_encode(&tid)),
            None,
         )
         .await;
         DIGESTS.with_borrow_mut(|list| {
            if let Some(d) = list.iter_mut().find(|x| x.channel_id == cid && x.generation == seq) {
               d.status = DigestStatus::Error;
               d.error = Some(ds.status_timeout.to_owned());
               d.reconnecting = false;
               d.updated_at = host::now();
            }
         });
         invalidate_channel_decoration(&cid);
         needs_ui_refresh = true;
         continue;
      }

      let poll_path = format!("/discord/ai-tasks/{}", url_encode(&tid));
      match bridge_request(http::Method::Get, &poll_path, None).await {
         Ok(raw) => {
            let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
               continue;
            };
            let task = val.get("task").unwrap_or(&val);
            let status = task.get("status").and_then(|v| v.as_str()).unwrap_or("");
            match status {
               "done" => {
                  let prov = task.get("provider").and_then(|v| v.as_str()).unwrap_or("AI").to_owned();
                  let text = task.get("result").and_then(|v| v.as_str()).unwrap_or("").to_owned();
                  let mut loc_label = None;
                  DIGESTS.with_borrow_mut(|list| {
                     if let Some(d) = list.iter_mut().find(|x| x.channel_id == cid && x.generation == seq) {
                        d.status = DigestStatus::Ready;
                        d.provider = Some(prov);
                        d.result = Some(text);
                        d.error = None;
                        d.reconnecting = false;
                        d.offline_since = None;
                        d.unseen = true;
                        d.updated_at = host::now();
                        loc_label = Some(d.location_label());
                     }
                  });
                  if let Some(loc) = loc_label {
                     invalidate_channel_decoration(&cid);
                     needs_ui_refresh = true;
                     let status_open_for_cid = STATUS_MODAL
                        .with_borrow(|s| s.as_ref().is_some_and(|st| st.channel_id == cid));
                     let no_modal_open = REPORT_MODAL.with_borrow(|s| s.is_none())
                        && STATUS_MODAL.with_borrow(|s| s.is_none())
                        && CENTER_MODAL.with_borrow(|s| s.is_none())
                        && TRANSLATE_MODAL.with_borrow(|s| s.is_none())
                        && CUSTOM_MODAL.with_borrow(|s| s.is_none());
                     let on_same_channel = current_place().channel.map(|c| c.to_string()).as_deref() == Some(cid.as_str());
                     if status_open_for_cid || (on_same_channel && no_modal_open) {
                        auto_open_channel = Some(cid.clone());
                     } else {
                        notify(
                           &format!("{} · {loc}", ds.notify_ready_title),
                           Some(ds.notify_ready_body),
                           true,
                        );
                     }
                  }
               },
               "error" => {
                  let err = task
                     .get("error")
                     .and_then(|v| v.as_str())
                     .unwrap_or("AI task failed")
                     .to_owned();
                  let mut loc_label = None;
                  DIGESTS.with_borrow_mut(|list| {
                     if let Some(d) = list.iter_mut().find(|x| x.channel_id == cid && x.generation == seq) {
                        d.status = DigestStatus::Error;
                        d.error = Some(err.clone());
                        d.reconnecting = false;
                        d.offline_since = None;
                        d.updated_at = host::now();
                        loc_label = Some(d.location_label());
                     }
                  });
                  if let Some(loc) = loc_label {
                     invalidate_channel_decoration(&cid);
                     needs_ui_refresh = true;
                     notify(
                        &format!("{} · {loc}", ds.notify_error_title),
                        Some(truncate_utf8(&err, 120)),
                        false,
                     );
                  }
               },
               "cancelled" => {
                  DIGESTS.with_borrow_mut(|list| {
                     list.retain(|x| !(x.channel_id == cid && x.generation == seq));
                  });
                  invalidate_channel_decoration(&cid);
                  needs_ui_refresh = true;
               },
               _ => {
                  DIGESTS.with_borrow_mut(|list| {
                     if let Some(d) = list.iter_mut().find(|x| x.channel_id == cid && x.generation == seq) {
                        if d.reconnecting {
                           d.reconnecting = false;
                           d.offline_since = None;
                           needs_ui_refresh = true;
                        }
                     }
                  });
               },
            }
         },
         Err(err) => {
            if err.contains("HTTP 404") {
               DIGESTS.with_borrow_mut(|list| {
                  if let Some(d) = list.iter_mut().find(|x| x.channel_id == cid && x.generation == seq) {
                     d.status = DigestStatus::Error;
                     d.error = Some(ds.status_conn_lost.to_owned());
                     d.reconnecting = false;
                     d.updated_at = host::now();
                  }
               });
               invalidate_channel_decoration(&cid);
               needs_ui_refresh = true;
            } else {
               let mut timed_out_offline = false;
               DIGESTS.with_borrow_mut(|list| {
                  if let Some(d) = list.iter_mut().find(|x| x.channel_id == cid && x.generation == seq) {
                     let since = *d.offline_since.get_or_insert(now);
                     d.reconnecting = true;
                     if now.saturating_sub(since) > DIGEST_OFFLINE_TIMEOUT_MS {
                        d.status = DigestStatus::Error;
                        d.error = Some(ds.status_conn_lost.to_owned());
                        d.reconnecting = false;
                        d.updated_at = host::now();
                        timed_out_offline = true;
                     }
                  }
               });
               if timed_out_offline {
                  invalidate_channel_decoration(&cid);
               }
               needs_ui_refresh = true;
            }
         },
      }
   }

   if needs_ui_refresh {
      refresh_digest_ui();
   }
   if let Some(cid) = auto_open_channel {
      open_channel_digest_report(&cid).await;
   }
   poll_chat_tick(place_changed).await;
}

fn ensure_chat_state<R>(f: impl FnOnce(&mut ChatState) -> R) -> R {
   CHAT_STATE.with_borrow_mut(|slot| {
      let st = slot.get_or_insert_with(ChatState::default);
      f(st)
   })
}

async fn resolve_active_chat_scope(scope: &str) -> (String, String) {
   if scope == "global" {
      return ("global".to_owned(), ct().scope_global.to_owned());
   }
   let Some(cid) = current_place().channel.map(|c| c.to_string()) else {
      return ("global".to_owned(), ct().scope_global.to_owned());
   };
   let (ch_name, _gid, g_name) = resolve_channel_context(&cid).await;
   let ch = if ch_name.starts_with('#') || ch_name.starts_with('@') || ch_name.starts_with("DM") {
      ch_name
   } else {
      format!("#{ch_name}")
   };
   let label = match g_name.as_deref().filter(|s| !s.is_empty()) {
      Some(g) => format!("{ch} · {g}"),
      None => ch,
   };
   (format!("channel:{cid}"), label)
}

async fn load_chat_history(scope_key: &str) -> Vec<ChatTurn> {
   let path = format!("/discord/ai-chats/{}", url_encode(scope_key));
   let Ok(raw) = bridge_request(http::Method::Get, &path, None).await else {
      return Vec::new();
   };
   let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
      return Vec::new();
   };
   val.get("messages")
      .and_then(|v| v.as_array())
      .map(|arr| {
         arr.iter()
            .filter_map(|item| {
               let role = item.get("role")?.as_str()?.to_owned();
               let raw_content = item.get("content")?.as_str()?.to_owned();
               let provider = item.get("provider").and_then(|v| v.as_str()).map(str::to_owned);
               let ts = item.get("ts").and_then(|v| v.as_u64()).unwrap_or(0);
               let (display, draft, actions) = if role == "assistant" {
                  let (d, dr, acts) = parse_assistant_directives(&raw_content);
                  let mapped = acts.into_iter().map(|a| (a, ChatActionStatus::Pending)).collect();
                  (if d.is_empty() { raw_content } else { d }, dr, mapped)
               } else {
                  (raw_content, None, Vec::new())
               };
               Some(ChatTurn {
                  role,
                  content: display,
                  provider,
                  ts,
                  draft,
                  actions,
               })
            })
            .collect()
      })
      .unwrap_or_default()
}

async fn save_chat_history(scope_key: &str, turns: &[ChatTurn]) {
   let serialized: Vec<serde_json::Value> = turns
      .iter()
      .map(|t| {
         serde_json::json!({
            "role": t.role,
            "content": t.content,
            "provider": t.provider,
            "ts": t.ts,
         })
      })
      .collect();
   let payload = serde_json::json!({ "messages": serialized });
   let path = format!("/discord/ai-chats/{}", url_encode(scope_key));
   let _ = bridge_request(http::Method::Put, &path, Some(&payload.to_string())).await;
}

fn render_chat_panel_contents() {
   let ui = t();
   let cs = ct();
   let now = host::now();

   ensure_chat_state(|st| {
      let Some(panel) = st.panel.as_mut() else {
         return;
      };
      let _ = panel.location_node.update(&Component::Text(Text {
         value: st.location_label.clone(),
         style: TextStyle::Muted,
         color: None,
      }));

      let scope_entries = vec![
         SelectEntry {
            value: "channel".to_owned(),
            label: cs.scope_channel.to_owned(),
         },
         SelectEntry {
            value: "global".to_owned(),
            label: cs.scope_global.to_owned(),
         },
      ];
      if let Some(snode) = panel.scope_node.as_ref() {
         let sel = Select {
            entries: scope_entries,
            selected: Some(st.scope.clone()),
         };
         let _ = snode.update_tabs(&sel);
      }
      if let Some(cbtn) = panel.context_btn.as_ref() {
         let _ = cbtn.update(&Component::Button(Button {
            label: cs.toggle_context.to_owned(),
            icon: None,
            style: ButtonStyle::Pill,
            active: st.include_context,
            disabled: false,
         }));
      }

      for child in panel.message_children.drain(..) {
         panel.messages_col.remove(&child);
      }
      st.msg_actions.clear();

      if st.turns.is_empty() {
         if let Ok(hint) = Node::create(
            Hook::ChatPanel.into(),
            &Component::Text(Text {
               value: cs.empty_hint.to_owned(),
               style: TextStyle::Muted,
               color: None,
            }),
         ) {
            push_tracked(&panel.messages_col, &mut panel.message_children, hint);
         }
      } else {
         let start_idx = st.turns.len().saturating_sub(24);
         for (offset, turn) in st.turns[start_idx..].iter().enumerate() {
            let turn_idx = start_idx + offset;
            if offset > 0 {
               if let Ok(div) = Node::create(Hook::ChatPanel.into(), &Component::Divider) {
                  push_tracked(&panel.messages_col, &mut panel.message_children, div);
               }
            }
            let header_label = if turn.role == "user" {
               cs.you_label.to_owned()
            } else {
               turn.provider.clone().unwrap_or_else(|| "IA".to_owned())
            };
            if let Ok(hdr) = Node::create(
               Hook::ChatPanel.into(),
               &Component::Text(Text {
                  value: header_label,
                  style: TextStyle::Label,
                  color: None,
               }),
            ) {
               push_tracked(&panel.messages_col, &mut panel.message_children, hdr);
            }

            if turn.role == "user" {
               if let Ok(body) = Node::create(
                  Hook::ChatPanel.into(),
                  &Component::Text(Text {
                     value: turn.content.clone(),
                     style: TextStyle::Body,
                     color: None,
                  }),
               ) {
                  push_tracked(&panel.messages_col, &mut panel.message_children, body);
               }
            } else {
               let mut dummy_links = Vec::new();
               let mut seen = Vec::new();
               render_rich_markdown_into(
                  &panel.messages_col,
                  &mut panel.message_children,
                  &turn.content,
                  &[],
                  &mut dummy_links,
                  &mut seen,
               );

               if let Some(draft_text) = turn.draft.as_ref() {
                  if let Ok(d_box) = Node::create(
                     Hook::ChatPanel.into(),
                     &Component::Text(Text {
                        value: draft_text.clone(),
                        style: TextStyle::Code,
                        color: None,
                     }),
                  ) {
                     push_tracked(&panel.messages_col, &mut panel.message_children, d_box);
                  }
               }

               // Proposed Discord write actions with explicit Confirm / Cancel buttons
               for (act_idx, (act, status)) in turn.actions.iter().enumerate() {
                  if let Ok(lbl) = Node::create(
                     Hook::ChatPanel.into(),
                     &Component::Text(Text {
                        value: format!("{}: {}", cs.action_title, act.summary),
                        style: TextStyle::Label,
                        color: None,
                     }),
                  ) {
                     push_tracked(&panel.messages_col, &mut panel.message_children, lbl);
                  }
                  if !act.content.is_empty() {
                     if let Ok(prev) = Node::create(
                        Hook::ChatPanel.into(),
                        &Component::Text(Text {
                           value: truncate_utf8(&act.content, 240).to_owned(),
                           style: TextStyle::Muted,
                           color: None,
                        }),
                     ) {
                        push_tracked(&panel.messages_col, &mut panel.message_children, prev);
                     }
                  }
                  match status {
                     ChatActionStatus::Pending => {
                        if let Ok(arow) = Node::create(
                           Hook::ChatPanel.into(),
                           &Component::Row(Stack {
                              gap: Space::Xs,
                              align: Align::Center,
                              wrap: true,
                           }),
                        ) {
                           let mut added = 0;
                           if st.msg_actions.len() < 254 {
                              let c_id = st.msg_actions.len() as u16;
                              st.msg_actions.push(ChatMsgActionKind::ConfirmAction(turn_idx, act_idx));
                              let style = if act.action == "delete_message" {
                                 ButtonStyle::Danger
                              } else {
                                 ButtonStyle::Primary
                              };
                              if let Ok(b) = Node::create(
                                 Hook::ChatMsgAction(c_id).into(),
                                 &Component::Button(Button {
                                    label: cs.btn_confirm.to_owned(),
                                    icon: None,
                                    style,
                                    active: false,
                                    disabled: false,
                                 }),
                              ) {
                                 arow.insert(&b, None);
                                 added += 1;
                              }
                           }
                           if st.msg_actions.len() < 254 {
                              let x_id = st.msg_actions.len() as u16;
                              st.msg_actions.push(ChatMsgActionKind::CancelAction(turn_idx, act_idx));
                              if let Ok(b) = Node::create(
                                 Hook::ChatMsgAction(x_id).into(),
                                 &Component::Button(Button {
                                    label: ui.btn_cancel.to_owned(),
                                    icon: None,
                                    style: ButtonStyle::Secondary,
                                    active: false,
                                    disabled: false,
                                 }),
                              ) {
                                 arow.insert(&b, None);
                                 added += 1;
                              }
                           }
                           if added > 0 {
                              push_tracked(&panel.messages_col, &mut panel.message_children, arow);
                           }
                        }
                     },
                     ChatActionStatus::Executed(msg) => {
                        if let Ok(st_txt) = Node::create(
                           Hook::ChatPanel.into(),
                           &Component::Text(Text {
                              value: format!("✓ {msg}"),
                              style: TextStyle::Muted,
                              color: None,
                           }),
                        ) {
                           push_tracked(&panel.messages_col, &mut panel.message_children, st_txt);
                        }
                     },
                     ChatActionStatus::Cancelled => {
                        if let Ok(st_txt) = Node::create(
                           Hook::ChatPanel.into(),
                           &Component::Text(Text {
                              value: cs.action_cancelled.to_owned(),
                              style: TextStyle::Muted,
                              color: None,
                           }),
                        ) {
                           push_tracked(&panel.messages_col, &mut panel.message_children, st_txt);
                        }
                     },
                  }
               }

               // Per-message Copy & Insert-into-composer buttons
               if st.msg_actions.len() < 252 {
                  if let Ok(qrow) = Node::create(
                     Hook::ChatPanel.into(),
                     &Component::Row(Stack {
                        gap: Space::Xs,
                        align: Align::Center,
                        wrap: true,
                     }),
                  ) {
                     let copy_payload = turn.draft.clone().unwrap_or_else(|| turn.content.clone());
                     let copy_idx = st.msg_actions.len() as u16;
                     st.msg_actions.push(ChatMsgActionKind::Copy(copy_payload.clone()));
                     if let Ok(b) = Node::create(
                        Hook::ChatMsgAction(copy_idx).into(),
                        &Component::Button(Button {
                           label: ui.btn_copy.to_owned(),
                           icon: None,
                           style: ButtonStyle::Pill,
                           active: false,
                           disabled: false,
                        }),
                     ) {
                        qrow.insert(&b, None);
                     }

                     let ins_idx = st.msg_actions.len() as u16;
                     st.msg_actions.push(ChatMsgActionKind::Insert(copy_payload));
                     if let Ok(b) = Node::create(
                        Hook::ChatMsgAction(ins_idx).into(),
                        &Component::Button(Button {
                           label: cs.btn_insert.to_owned(),
                           icon: None,
                           style: ButtonStyle::Pill,
                           active: false,
                           disabled: false,
                        }),
                     ) {
                        qrow.insert(&b, None);
                     }
                     push_tracked(&panel.messages_col, &mut panel.message_children, qrow);
                  }
               }
            }
         }
      }

      if let Some(run) = st.running.as_ref() {
         let elapsed = format_elapsed(now.saturating_sub(run.started_at));
         let _ = panel.status_node.update(&Component::Text(Text {
            value: format!("{} ({elapsed})", cs.thinking),
            style: TextStyle::Muted,
            color: None,
         }));
         let _ = panel.send_btn.update(&Component::Button(Button {
            label: ui.btn_cancel.to_owned(),
            icon: None,
            style: ButtonStyle::Danger,
            active: false,
            disabled: false,
         }));
      } else {
         let _ = panel.status_node.update(&Component::Text(Text {
            value: String::new(),
            style: TextStyle::Muted,
            color: None,
         }));
         let _ = panel.send_btn.update(&Component::Button(Button {
            label: cs.btn_send.to_owned(),
            icon: None,
            style: ButtonStyle::Pill,
            active: true,
            disabled: false,
         }));
      }
   });
}

async fn toggle_or_open_chat_panel() {
   let already_open = ensure_chat_state(|st| st.panel.is_some());
   if already_open {
      ensure_chat_state(|st| st.panel = None);
      return;
   }

   let (scope, include_context) = ensure_chat_state(|st| (st.scope.clone(), st.include_context));
   let (scope_key, location_label) = resolve_active_chat_scope(&scope).await;
   let turns = load_chat_history(&scope_key).await;

   let cs = ct();
   let Ok(root) = Node::create(
      Hook::ChatPanel.into(),
      &Component::Column(Stack {
         gap: Space::Sm,
         align: Align::Stretch,
         wrap: false,
      }),
   ) else {
      return;
   };

   // Compact header controls right inside the floating panel's titlebar
   let mut context_btn = None;
   let header_node = Node::create(
      Hook::ChatPanel.into(),
      &Component::Row(Stack {
         gap: Space::Xs,
         align: Align::Center,
         wrap: false,
      }),
   )
   .ok();
   if let Some(ref hdr) = header_node {
      if let Ok(cbtn) = Node::create(
         Hook::ChatContextToggle.into(),
         &Component::Button(Button {
            label: cs.toggle_context.to_owned(),
            icon: None,
            style: ButtonStyle::Pill,
            active: include_context,
            disabled: false,
         }),
      ) {
         hdr.insert(&cbtn, None);
         context_btn = Some(cbtn);
      }
      if let Ok(clear_btn) = Node::create(
         Hook::ChatClear.into(),
         &Component::Button(Button {
            label: cs.btn_clear.to_owned(),
            icon: Some(Icon::Mana("Trash".to_owned())),
            style: ButtonStyle::Icon,
            active: false,
            disabled: false,
         }),
      ) {
         hdr.insert(&clear_btn, None);
      }
   }

   // Clean single-line underline Tabs (`Chat` | `Global`) + resolved location label
   let mut scope_node = None;
   let sel = Select {
      entries: vec![
         SelectEntry {
            value: "channel".to_owned(),
            label: cs.scope_channel.to_owned(),
         },
         SelectEntry {
            value: "global".to_owned(),
            label: cs.scope_global.to_owned(),
         },
      ],
      selected: Some(scope.clone()),
   };
   if let Ok(tabs) = Node::create_tabs(Hook::ChatScopeSelect.into(), &sel) {
      root.insert(&tabs, None);
      scope_node = Some(tabs);
   }

   let Ok(location_node) = Node::create(
      Hook::ChatPanel.into(),
      &Component::Text(Text {
         value: location_label.clone(),
         style: TextStyle::Label,
         color: None,
      }),
   ) else {
      return;
   };
   root.insert(&location_node, None);

   if let Ok(div) = Node::create(Hook::ChatPanel.into(), &Component::Divider) {
      root.insert(&div, None);
   }

   let Ok(scroll) = Node::create(
      Hook::ChatPanel.into(),
      &Component::Scroll(Scroll {
         max_height: Some(410),
         columns: 1,
      }),
   ) else {
      return;
   };
   let Ok(messages_col) = Node::create(
      Hook::ChatPanel.into(),
      &Component::Column(Stack {
         gap: Space::Sm,
         align: Align::Stretch,
         wrap: false,
      }),
   ) else {
      return;
   };
   scroll.insert(&messages_col, None);
   root.insert(&scroll, None);

   let Ok(status_node) = Node::create(
      Hook::ChatPanel.into(),
      &Component::Text(Text {
         value: String::new(),
         style: TextStyle::Muted,
         color: None,
      }),
   ) else {
      return;
   };
   root.insert(&status_node, None);

   // Compact single-line composer bar: Input + compact Send pill beside it
   let Ok(composer_row) = Node::create(
      Hook::ChatPanel.into(),
      &Component::Row(Stack {
         gap: Space::Xs,
         align: Align::Center,
         wrap: false,
      }),
   ) else {
      return;
   };
   let Ok(input_node) = Node::create(
      Hook::ChatInput.into(),
      &Component::Input(Input {
         initial: String::new(),
         placeholder: cs.input_placeholder.to_owned(),
         style: InputStyle::Plain,
         multiline: false,
      }),
   ) else {
      return;
   };
   let Ok(send_btn) = Node::create(
      Hook::ChatSend.into(),
      &Component::Button(Button {
         label: cs.btn_send.to_owned(),
         icon: None,
         style: ButtonStyle::Pill,
         active: true,
         disabled: false,
      }),
   ) else {
      return;
   };
   composer_row.insert(&input_node, None);
   composer_row.insert(&send_btn, None);
   root.insert(&composer_row, None);

   let look = FloatingPanel {
      at:            None,
      minimized:     false,
      drag_anywhere: false,
      minimizable:   true,
      closable:      true,
      max_height:    PanelHeight::Fixed(620.0),
      width:         PanelWidth::Fixed(480.0),
      min_width:     Some(400.0),
      max_width:     Some(660.0),
   };

   if let Ok(mounted) = open_floating_panel(cs.title, look, &root, header_node.as_ref()) {
      ensure_chat_state(|st| {
         st.scope_key = scope_key;
         st.location_label = location_label;
         st.turns = turns;
         st.input_text.clear();
         st.panel = Some(ChatPanelUi {
            _mounted: mounted,
            location_node,
            scope_node,
            context_btn,
            messages_col,
            message_children: Vec::new(),
            status_node,
            input_node,
            send_btn,
         });
      });
      render_chat_panel_contents();
   }
}

async fn send_chat_message(explicit_text: Option<String>) {
   let (user_text, is_running, include_context, scope_key, location_label, prior_turns) =
      ensure_chat_state(|st| {
         let text = explicit_text.unwrap_or_else(|| st.input_text.clone());
         (
            text.trim().to_owned(),
            st.running.is_some(),
            st.include_context,
            st.scope_key.clone(),
            st.location_label.clone(),
            st.turns.clone(),
         )
      });

   if is_running {
      cancel_chat_task().await;
      return;
   }
   if user_text.is_empty() {
      return;
   }

   let now = host::now();
   let updated_turns = ensure_chat_state(|st| {
      st.input_text.clear();
      if let Some(p) = st.panel.as_ref() {
         p.input_node.set_input("");
      }
      st.turns.push(ChatTurn {
         role:     "user".to_owned(),
         content:  user_text.clone(),
         provider: None,
         ts:       now,
         draft:    None,
         actions:  Vec::new(),
      });
      if st.turns.len() > 40 {
         let drop_n = st.turns.len() - 40;
         st.turns.drain(..drop_n);
      }
      st.turns.clone()
   });
   render_chat_panel_contents();
   save_chat_history(&scope_key, &updated_turns).await;

   let opts = Options::load();
   let lang = active_language();
   let active_cid = current_place().channel.map(|c| c.to_string());

   // Build context block: optional recent channel/DM messages + recent chat turns
   let mut context_blob = String::new();
   let mut has_channel_context = false;
   if include_context {
      if let Some(ref cid) = active_cid {
         if !is_channel_blocked(cid, &opts.blocked_digest_channels) {
            if let Ok(resp) = discord::get(format!("/channels/{cid}/messages?limit=35")).await {
               if let Ok(list) = serde_json::from_str::<Vec<serde_json::Value>>(&resp.body) {
                  let mut lines = Vec::new();
                  for m in list.iter().rev() {
                     let mid = m.get("id").and_then(|v| v.as_str()).unwrap_or("");
                     let ts = m.get("timestamp").and_then(|v| v.as_str()).unwrap_or("").chars().take(16).collect::<String>();
                     let author = m
                        .get("author")
                        .and_then(|a| {
                           a.get("global_name")
                              .and_then(|v| v.as_str())
                              .filter(|s| !s.is_empty())
                              .or_else(|| a.get("username").and_then(|v| v.as_str()))
                        })
                        .unwrap_or("user");
                     let content = strip_gif_urls(m.get("content").and_then(|v| v.as_str()).unwrap_or(""));
                     let trimmed = content.trim();
                     if trimmed.is_empty() {
                        continue;
                     }
                     lines.push(format!("[{ts} | id:{mid}] {author}: {}", truncate_utf8(trimmed, 800)));
                  }
                  if !lines.is_empty() {
                     has_channel_context = true;
                     context_blob.push_str("=== Recent Discord messages in active chat ===\n");
                     for l in lines {
                        if context_blob.len() + l.len() > 28_000 {
                           break;
                        }
                        context_blob.push_str(&l);
                        context_blob.push('\n');
                     }
                     context_blob.push('\n');
                  }
               }
            }
         }
      }
   }

   if !prior_turns.is_empty() {
      context_blob.push_str("=== Previous conversation with user ===\n");
      let start = prior_turns.len().saturating_sub(10);
      for turn in &prior_turns[start..] {
         let who = if turn.role == "user" { "User" } else { "Assistant" };
         let snippet = truncate_utf8(&turn.content, 1_500);
         context_blob.push_str(&format!("{who}: {snippet}\n\n"));
      }
   }
   context_blob.push_str("=== Latest user message ===\n");
   context_blob.push_str(&user_text);

   let prompt = build_chat_assistant_prompt(
      lang,
      &location_label,
      active_cid.as_deref(),
      has_channel_context,
   );
   let payload = serde_json::json!({
      "kind": "ai_chat",
      "show_note": false,
      "message_id": "",
      "channel_id": active_cid.unwrap_or_default(),
      "prompt": prompt,
      "original_content": context_blob,
      "provider": opts.ai_provider.trim(),
      "default_model": opts.ai_model.trim(),
      "custom_bin": opts.ai_custom_bin.trim(),
      "custom_args": opts.ai_custom_args,
      "exec_mode": opts.ai_exec_mode.trim(),
   });

   match bridge_request(http::Method::Post, "/discord/ai-tasks", Some(&payload.to_string())).await {
      Ok(raw) => {
         let tid = serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .and_then(|v| v.get("task")?.get("id")?.as_str().map(str::to_owned));
         if let Some(task_id) = tid {
            ensure_chat_state(|st| {
               st.running = Some(ChatRunningTask {
                  task_id,
                  scope_key: scope_key.clone(),
                  started_at: host::now(),
               });
            });
            render_chat_panel_contents();
         }
      },
      Err(err) => {
         toast(truncate_utf8(&err, 140));
         render_chat_panel_contents();
      },
   }
}

async fn cancel_chat_task() {
   let tid = ensure_chat_state(|st| st.running.take().map(|r| r.task_id));
   render_chat_panel_contents();
   if let Some(task_id) = tid {
      let _ = bridge_request(
         http::Method::Post,
         &format!("/discord/ai-tasks/{}/cancel", url_encode(&task_id)),
         None,
      )
      .await;
   }
}

async fn execute_confirmed_chat_action(turn_idx: usize, act_idx: usize) {
   let action_opt = ensure_chat_state(|st| {
      st.turns
         .get(turn_idx)
         .and_then(|t| t.actions.get(act_idx))
         .map(|(a, _)| a.clone())
   });
   let Some(act) = action_opt else {
      return;
   };

   let res = match act.action.as_str() {
      "send_message" => {
         let mut body = serde_json::json!({ "content": act.content });
         if !act.reply_to.is_empty() {
            body["message_reference"] = serde_json::json!({ "message_id": act.reply_to });
         }
         discord_write::send(discord_write::Write {
            method: discord_write::WriteMethod::Post,
            path:   format!("/channels/{}/messages", act.channel_id),
            body:   Some(body.to_string()),
         })
         .await
         .map(|_| ct().action_done.to_owned())
         .map_err(|e| format!("{e:?}"))
      },
      "react" => discord_write::send(discord_write::Write {
         method: discord_write::WriteMethod::Put,
         path:   format!(
            "/channels/{}/messages/{}/reactions/{}/@me",
            act.channel_id,
            act.message_id,
            url_encode(&act.emoji)
         ),
         body:   None,
      })
      .await
      .map(|_| ct().action_done.to_owned())
      .map_err(|e| format!("{e:?}")),
      "edit_message" => discord_write::send(discord_write::Write {
         method: discord_write::WriteMethod::Patch,
         path:   format!("/channels/{}/messages/{}", act.channel_id, act.message_id),
         body:   Some(serde_json::json!({ "content": act.content }).to_string()),
      })
      .await
      .map(|_| ct().action_done.to_owned())
      .map_err(|e| format!("{e:?}")),
      "delete_message" => discord_write::send(discord_write::Write {
         method: discord_write::WriteMethod::Delete,
         path:   format!("/channels/{}/messages/{}", act.channel_id, act.message_id),
         body:   None,
      })
      .await
      .map(|_| ct().action_done.to_owned())
      .map_err(|e| format!("{e:?}")),
      "pin_message" => discord_write::send(discord_write::Write {
         method: discord_write::WriteMethod::Put,
         path:   format!("/channels/{}/pins/{}", act.channel_id, act.message_id),
         body:   None,
      })
      .await
      .map(|_| ct().action_done.to_owned())
      .map_err(|e| format!("{e:?}")),
      other => Err(format!("Unsupported action: {other}")),
   };

   let status_msg = match res {
      Ok(ok) => ok,
      Err(e) => format!("Error: {}", truncate_utf8(&e, 100)),
   };
   ensure_chat_state(|st| {
      if let Some(t) = st.turns.get_mut(turn_idx) {
         if let Some((_, status)) = t.actions.get_mut(act_idx) {
            *status = ChatActionStatus::Executed(status_msg.clone());
         }
      }
   });
   toast(&status_msg);
   render_chat_panel_contents();
}

async fn poll_chat_tick(place_changed: bool) {
   // Sync floating panel with newly active channel when in "channel" scope
   let should_switch = place_changed
      && ensure_chat_state(|st| st.panel.is_some() && st.scope == "channel" && st.running.is_none());
   if should_switch {
      let (new_key, new_label) = resolve_active_chat_scope("channel").await;
      let changed = ensure_chat_state(|st| st.scope_key != new_key || st.location_label != new_label);
      if changed {
         let loaded = load_chat_history(&new_key).await;
         ensure_chat_state(|st| {
            st.scope_key = new_key;
            st.location_label = new_label;
            st.turns = loaded;
         });
         render_chat_panel_contents();
      }
   }

   let running = ensure_chat_state(|st| {
      st.running
         .as_ref()
         .map(|r| (r.task_id.clone(), r.scope_key.clone(), r.started_at))
   });
   let Some((tid, scope_key, started_at)) = running else {
      return;
   };

   if host::now().saturating_sub(started_at) > DIGEST_HARD_TIMEOUT_MS {
      cancel_chat_task().await;
      toast(dt().status_timeout);
      return;
   }

   let poll_path = format!("/discord/ai-tasks/{}", url_encode(&tid));
   match bridge_request(http::Method::Get, &poll_path, None).await {
      Ok(raw) => {
         let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return;
         };
         let task = val.get("task").unwrap_or(&val);
         match task.get("status").and_then(|v| v.as_str()).unwrap_or("") {
            "done" => {
               let prov = task.get("provider").and_then(|v| v.as_str()).unwrap_or("AI").to_owned();
               let raw_reply = task.get("result").and_then(|v| v.as_str()).unwrap_or("").to_owned();
               let (display, draft, actions) = parse_assistant_directives(&raw_reply);
               let mapped_actions = actions
                  .into_iter()
                  .map(|a| (a, ChatActionStatus::Pending))
                  .collect();
               let (panel_open, turns_to_save) = ensure_chat_state(|st| {
                  st.running = None;
                  if st.scope_key == scope_key {
                     st.turns.push(ChatTurn {
                        role:     "assistant".to_owned(),
                        content:  if display.is_empty() { raw_reply.clone() } else { display },
                        provider: Some(prov.clone()),
                        ts:       host::now(),
                        draft,
                        actions:  mapped_actions,
                     });
                  }
                  (st.panel.is_some(), st.turns.clone())
               });
               save_chat_history(&scope_key, &turns_to_save).await;
               render_chat_panel_contents();
               if !panel_open {
                  notify(ct().title, Some(truncate_utf8(&raw_reply, 120)), false);
               }
            },
            "error" => {
               let err = task
                  .get("error")
                  .and_then(|v| v.as_str())
                  .unwrap_or("AI error")
                  .to_owned();
               ensure_chat_state(|st| st.running = None);
               render_chat_panel_contents();
               toast(truncate_utf8(&err, 140));
            },
            "cancelled" => {
               ensure_chat_state(|st| st.running = None);
               render_chat_panel_contents();
            },
            _ => {
               render_chat_panel_contents();
            },
         }
      },
      Err(_) => {
         render_chat_panel_contents();
      },
   }
}

fn open_language_picker_dialog() {
   let ui = t();
   let current_code = load_last_target_lang();
   let (entries, selected) = build_select_entries("", &current_code);

   let Ok(root) = Node::create(
      Hook::TranslateDialog.into(),
      &Component::Column(Stack {
         gap: Space::Sm,
         align: Align::Stretch,
         wrap: false,
      }),
   ) else {
      return;
   };
   let Ok(search_node) = Node::create(
      Hook::TranslateSearch.into(),
      &Component::Input(Input {
         initial: String::new(),
         placeholder: ui.modal_lang_search_ph.to_owned(),
         style: InputStyle::Search,
         multiline: false,
      }),
   ) else {
      return;
   };
   let Ok(select_node) = Node::create_select(
      Hook::TranslateSelect.into(),
      &Select {
         entries,
         selected: Some(selected.clone()),
      },
   ) else {
      return;
   };
   let Ok(count_node) = Node::create(
      Hook::TranslateDialog.into(),
      &Component::Text(Text {
         value: format!(
            "{} {}",
            languages::LIVING_LANGUAGES.len(),
            ui.modal_lang_count_suffix
         ),
         style: TextStyle::Muted,
         color: None,
      }),
   ) else {
      return;
   };
   root.insert(&search_node, None);
   root.insert(&select_node, None);
   root.insert(&count_node, None);

   let Ok(footer) = Node::create(
      Hook::TranslateDialog.into(),
      &Component::Row(Stack {
         gap: Space::Sm,
         align: Align::Center,
         wrap: false,
      }),
   ) else {
      return;
   };
   if let Ok(cancel_btn) = Node::create(
      Hook::TranslateCancel.into(),
      &Component::Button(Button {
         label: ui.btn_cancel.to_owned(),
         icon: None,
         style: ButtonStyle::Secondary,
         active: false,
         disabled: false,
      }),
   ) {
      footer.insert(&cancel_btn, None);
   }
   if let Ok(ok_btn) = Node::create(
      Hook::TranslateConfirm.into(),
      &Component::Button(Button {
         label: ui.btn_save_lang.to_owned(),
         icon: None,
         style: ButtonStyle::Primary,
         active: false,
         disabled: false,
      }),
   ) {
      footer.insert(&ok_btn, None);
   }

   if let Ok(mounted) = open_dialog(
      &Dialog {
         title: ui.modal_lang_settings_title.to_owned(),
         subtitle: Some(ui.modal_lang_settings_sub.to_owned()),
         size: DialogSize::Medium,
      },
      &root,
      Some(&footer),
   ) {
      TRANSLATE_MODAL.with_borrow_mut(|slot| {
         *slot = Some(TranslateModalState {
            _mounted: mounted,
            select_node,
            count_node,
            selected,
         });
      });
   }
}

fn open_custom_tool_dialog() {
   let ui = t();
   let opts = Options::load();
   let Ok(root) = Node::create(
      Hook::CustomDialog.into(),
      &Component::Column(Stack {
         gap: Space::Sm,
         align: Align::Stretch,
         wrap: false,
      }),
   ) else {
      return;
   };
   let Ok(bin_label) = Node::create(
      Hook::CustomDialog.into(),
      &Component::Text(Text {
         value: ui.modal_custom_bin_label.to_owned(),
         style: TextStyle::Label,
         color: None,
      }),
   ) else {
      return;
   };
   let Ok(bin_input) = Node::create(
      Hook::CustomBinInput.into(),
      &Component::Input(Input {
         initial: opts.ai_custom_bin.clone(),
         placeholder: "/usr/local/bin/my-ai or C:\\tools\\ai.exe".to_owned(),
         style: InputStyle::Plain,
         multiline: false,
      }),
   ) else {
      return;
   };
   let Ok(args_label) = Node::create(
      Hook::CustomDialog.into(),
      &Component::Text(Text {
         value: ui.modal_custom_args_label.to_owned(),
         style: TextStyle::Label,
         color: None,
      }),
   ) else {
      return;
   };
   let Ok(args_input) = Node::create(
      Hook::CustomArgsInput.into(),
      &Component::Input(Input {
         initial: opts.ai_custom_args.clone(),
         placeholder: "--print \"{prompt}\"".to_owned(),
         style: InputStyle::Plain,
         multiline: false,
      }),
   ) else {
      return;
   };
   let Ok(mode_label) = Node::create(
      Hook::CustomDialog.into(),
      &Component::Text(Text {
         value: ui.modal_custom_mode_label.to_owned(),
         style: TextStyle::Label,
         color: None,
      }),
   ) else {
      return;
   };
   let mode_entries: Vec<SelectEntry> = EXEC_MODE_OPTIONS
      .iter()
      .map(|(v, _)| {
         let label = match *v {
            "cli" => ui.exec_cli,
            "stdin" => ui.exec_stdin,
            "desktop" => ui.exec_desktop,
            _ => ui.exec_auto,
         };
         SelectEntry {
            value: (*v).to_owned(),
            label: label.to_owned(),
         }
      })
      .collect();
   let Ok(mode_select) = Node::create_select(
      Hook::CustomModeSelect.into(),
      &Select {
         entries: mode_entries,
         selected: Some(opts.ai_exec_mode.clone()),
      },
   ) else {
      return;
   };

   root.insert(&bin_label, None);
   root.insert(&bin_input, None);
   root.insert(&args_label, None);
   root.insert(&args_input, None);
   root.insert(&mode_label, None);
   root.insert(&mode_select, None);

   let Ok(footer) = Node::create(
      Hook::CustomDialog.into(),
      &Component::Row(Stack {
         gap: Space::Sm,
         align: Align::Center,
         wrap: false,
      }),
   ) else {
      return;
   };
   if let Ok(cancel_btn) = Node::create(
      Hook::CustomCancel.into(),
      &Component::Button(Button {
         label: ui.btn_cancel.to_owned(),
         icon: None,
         style: ButtonStyle::Secondary,
         active: false,
         disabled: false,
      }),
   ) {
      footer.insert(&cancel_btn, None);
   }
   if let Ok(save_btn) = Node::create(
      Hook::CustomSave.into(),
      &Component::Button(Button {
         label: ui.btn_save.to_owned(),
         icon: None,
         style: ButtonStyle::Primary,
         active: false,
         disabled: false,
      }),
   ) {
      footer.insert(&save_btn, None);
   }

   if let Ok(mounted) = open_dialog(
      &Dialog {
         title: ui.modal_custom_title.to_owned(),
         subtitle: Some(ui.modal_custom_sub.to_owned()),
         size: DialogSize::Medium,
      },
      &root,
      Some(&footer),
   ) {
      CUSTOM_MODAL.with_borrow_mut(|slot| {
         *slot = Some(CustomModalState {
            _mounted: mounted,
            bin: opts.ai_custom_bin,
            args: opts.ai_custom_args,
            mode: opts.ai_exec_mode,
         });
      });
   }
}

fn build_select_entries(query: &str, selected: &str) -> (Vec<SelectEntry>, String) {
   let matches = filter_languages(query);
   let mut entries: Vec<SelectEntry> = matches
      .iter()
      .map(|l| SelectEntry {
         value: l.code.to_owned(),
         label: l.display_label(),
      })
      .collect();
   let effective_selected = if entries.iter().any(|e| e.value == selected) {
      selected.to_owned()
   } else if let Some(first) = entries.first() {
      first.value.clone()
   } else {
      entries.push(SelectEntry {
         value: selected.to_owned(),
         label: find_by_code(selected)
            .map(|l| l.display_label())
            .unwrap_or_else(|| "Spanish - Español (es)".to_owned()),
      });
      selected.to_owned()
   };
   (entries, effective_selected)
}

async fn submit_ai_task(
   mid: Snowflake,
   channel: Option<String>,
   guild: Option<String>,
   author: Option<String>,
   content: String,
   prompt: String,
   label_suffix: &str,
   pending_msg: &str,
) {
   let opts = Options::load();
   if channel
      .as_deref()
      .is_some_and(|cid| is_channel_blocked(cid, &opts.blocked_digest_channels))
   {
      toast(t().err_channel_blocked);
      return;
   }
   let task = serde_json::json!({
      "message_id": mid.to_string(),
      "channel_id": channel,
      "guild_id": guild,
      "author_id": author,
      "original_content": content,
      "prompt": prompt,
      "label_suffix": label_suffix,
      "provider": opts.ai_provider.trim(),
      "default_model": opts.ai_model.trim(),
      "custom_bin": opts.ai_custom_bin.trim(),
      "custom_args": opts.ai_custom_args,
      "exec_mode": opts.ai_exec_mode.trim(),
   });
   match bridge_request(http::Method::Post, "/discord/ai-tasks", Some(&task.to_string())).await {
      Ok(_) => {
         set_note(mid, format!("> *⏳ {pending_msg}*"));
         toast(pending_msg);
      },
      Err(e) => toast(truncate_utf8(&format!("{} {e}", t().err_ai_bridge), 120)),
   }
}

fn set_note(id: Snowflake, text: String) {
   NOTES.with_borrow_mut(|notes| {
      notes.retain(|(k, _)| *k != id);
      notes.push((id, text));
      if notes.len() > MAX_NOTES {
         notes.remove(0);
      }
   });
   DECORATOR.with_borrow(|d| {
      if let Some(dec) = d.as_ref() {
         dec.invalidate(Some(id));
      }
   });
}

fn clear_note(id: Snowflake) {
   NOTES.with_borrow_mut(|notes| notes.retain(|(k, _)| *k != id));
   DECORATOR.with_borrow(|d| {
      if let Some(dec) = d.as_ref() {
         dec.invalidate(Some(id));
      }
   });
}

async fn open_bridge_status_dialog() {
   let ui = t();
   let opts = Options::load();
   let lang = active_language();
   let (sub, body) = match bridge_request(http::Method::Get, "/health", None).await {
      Ok(raw) => match serde_json::from_str::<serde_json::Value>(&raw) {
         Ok(v) => {
            let ver = v.get("bridgeVersion").and_then(|x| x.as_str()).unwrap_or("?");
            let rt = v.get("runtime").and_then(|x| x.as_str()).unwrap_or("rust");
            let up = v.get("uptimeSeconds").and_then(|x| x.as_u64()).unwrap_or(0);
            let conn = v.get("pluginConnected").and_then(|x| x.as_bool()).unwrap_or(false);
            let evs = v.get("eventsBuffered").and_then(|x| x.as_u64()).unwrap_or(0);
            let tasks = v.get("aiTasksBuffered").and_then(|x| x.as_u64()).unwrap_or(0);
            let model = if opts.ai_model.trim().is_empty() { "default" } else { opts.ai_model.trim() };
            let report = format!(
               "Plugin: v{PLUGIN_VERSION}\n\
                Bridge: v{ver} ({rt})\n\
                URL: {}\n\
                Connected: {}\n\
                Uptime: {up}s\n\
                AI Provider: {} (model: {model})\n\
                Language: {}\n\
                Events buffered: {evs}\n\
                AI tasks buffered: {tasks}",
               opts.bridge_url,
               if conn { "Yes" } else { "No" },
               opts.ai_provider,
               lang.display_label(),
            );
            (format!("OK · v{ver}"), report)
         },
         Err(_) => ("OK".to_owned(), raw),
      },
      Err(e) => (
         "Offline".to_owned(),
         format!("Could not reach bridge at {}:\n{e}", opts.bridge_url),
      ),
   };
   open_report_dialog(
      ui.s_status_title.to_owned(),
      sub,
      body,
      &ResolvedEntities::default(),
      None,
   );
}

fn icon_choice(label: &str, mana_icon: &str) -> Choice {
   Choice {
      label: label.to_owned(),
      icon: Some(Icon::Mana(mana_icon.to_owned())),
      danger: false,
   }
}

fn is_full_json_event(name: &str) -> bool {
   !matches!(name, "PRESENCE_UPDATE" | "SESSIONS_REPLACE")
}

#[sunbird_sdk::plugin(
   tags: Hook,
   grants: [http, discord_read, discord_write, gateway],
   description: "MCP, CLI, and inline AI integration for Discord Phoenix.",
   version: "1.1.0",
   author: "estereg",
   min_sunbird: "2026.12.19.2012",
   enabled: true,
)]
impl Plugin for DiscordMcp {
   async fn init() -> Result<(), String> {
      define_settings_page();
      migrate_legacy_connection_settings();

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

      let actions = register_ui_actions();

      if let Ok(dec) = decorate(Hook::NoteDecorate.into(), Decoration::MessageContentMarkup.name(), 0) {
         DECORATOR.with_borrow_mut(|slot| *slot = Some(dec));
      }
      if let Ok(ch_dec) = decorate(Hook::ChannelDecorate.into(), Decoration::ChannelEnd.name(), 0) {
         CHANNEL_DECORATOR.with_borrow_mut(|slot| *slot = Some(ch_dec));
      }
      if let Ok(panel) = add_user_panel(None) {
         USER_PANEL.with_borrow_mut(|slot| *slot = Some(panel));
      }
      if let Ok(btn) = Node::create(
         Hook::HeaderDigestBtn.into(),
         &Component::Button(Button {
            label: t().menu_channel_digest.to_owned(),
            icon: Some(Icon::Mana("ListBullets".to_owned())),
            style: ButtonStyle::Icon,
            active: false,
            disabled: false,
         }),
      ) {
         if let Ok(mounted) = mount(Slot::HeaderActions.name(), &btn) {
            HEADER_DIGEST.with_borrow_mut(|slot| {
               *slot = Some(HeaderDigestState {
                  _mounted: mounted,
                  button: btn,
               });
            });
         }
      }

      let mut mounted_handles = Vec::new();
      if let Ok(chat_btn) = Node::create(
         Hook::ChatToggleBtn.into(),
         &Component::Button(Button {
            label: ct().shortcut_tooltip.to_owned(),
            icon: Some(Icon::Mana("Sparkles".to_owned())),
            style: ButtonStyle::Icon,
            active: false,
            disabled: false,
         }),
      ) {
         if let Ok(m) = mount(Slot::ComposerActions.name(), &chat_btn) {
            mounted_handles.push(m);
         }
      }
      if let Ok(sc) = add_shortcut(
         Hook::ChatShortcut.into(),
         &Shortcut {
            key:   "a".to_owned(),
            ctrl:  true,
            shift: true,
            alt:   false,
         },
      ) {
         mounted_handles.push(sc);
      }

      HELD.with(|h| {
         *h.borrow_mut() = Some(Held {
            _subs: subs,
            _actions: actions,
            _mounted: mounted_handles,
            looks: Vec::new(),
            tweaks: Vec::new(),
         });
      });

      host::defer(Hook::Sync.into(), 0);
      host::defer(Hook::Rpc.into(), 0);
      host::defer(Hook::DigestTick.into(), 0);

      Ok(())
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
         Hook::DigestTick => {
            poll_digests_tick().await;
            host::sleep(1000).await;
            host::defer(Hook::DigestTick.into(), 0);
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

   fn action_visible(tag: Hook, message: &Message) -> bool {
      if matches!(tag, Hook::AiButton | Hook::SummarizeButton | Hook::TranslateButton) {
         let opts = Options::load();
         let enabled = match tag {
            Hook::TranslateButton => opts.show_hover_translate,
            Hook::SummarizeButton => opts.show_hover_summarize,
            Hook::AiButton => opts.show_hover_ask_ai,
            _ => true,
         };
         if !enabled {
            return false;
         }
         let has_text = message.content().is_some_and(|c| !c.trim().is_empty());
         if !has_text {
            return false;
         }
         let author_id = message.author().and_then(|u| u.id());
         let me = host::current_user();
         return match (author_id, me) {
            (Some(a), Some(m)) => a != m,
            _ => true,
         };
      }
      true
   }

   async fn setting_changed(key: String, value: settings::Value) {
      match (key.as_str(), value) {
         ("target_language", settings::Value::Text(code)) => {
            if let Some(lang) = find_by_code(code.trim()) {
               if let Ok(json) = serde_json::to_string(lang.code) {
                  let _ = storage::set("last_target_lang", &json);
               }
               apply_language_globally();
               toast(&format!("{} {}", t().toast_lang_updated, lang.display_label()));
            }
         },
         ("bridge_url", settings::Value::Text(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
               let _ = settings::set("bridge_url", &settings::Value::Text("http://127.0.0.1:7842".into()));
            } else if !is_loopback_url(trimmed) {
               toast(t().err_loopback_url);
               let _ = settings::set("bridge_url", &settings::Value::Text("http://127.0.0.1:7842".into()));
            }
         },
         _ => {},
      }
   }

   async fn setting_pressed(key: String) {
      match key.as_str() {
         "target_language_picker" | "search_language_btn" => open_language_picker_dialog(),
         "custom_tool_btn" => open_custom_tool_dialog(),
         "bridge_status_btn" => open_bridge_status_dialog().await,
         _ => {},
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      match (tag, event) {
         (Hook::TranslateDialog, UiEvent::Dismissed) | (Hook::TranslateCancel, UiEvent::Press) => {
            TRANSLATE_MODAL.with_borrow_mut(|slot| *slot = None);
         },
         (Hook::TranslateSearch, UiEvent::Input(query)) => {
            TRANSLATE_MODAL.with_borrow_mut(|slot| {
               if let Some(st) = slot.as_mut() {
                  let (entries, effective) = build_select_entries(&query, &st.selected);
                  let count = filter_languages(&query).len();
                  st.selected = effective.clone();
                  let _ = st.select_node.update_select(&Select {
                     entries,
                     selected: Some(effective),
                  });
                  let ui = t();
                  let _ = st.count_node.update(&Component::Text(Text {
                     value: if count == 0 {
                        ui.modal_lang_no_matches.to_owned()
                     } else {
                        format!("{count} {}", ui.modal_lang_count_suffix)
                     },
                     style: TextStyle::Muted,
                     color: None,
                  }));
               }
            });
         },
         (Hook::TranslateSelect, UiEvent::Input(code)) => {
            TRANSLATE_MODAL.with_borrow_mut(|slot| {
               if let Some(st) = slot.as_mut() {
                  st.selected = code;
               }
            });
         },
         (Hook::TranslateConfirm, UiEvent::Press) => {
            let taken = TRANSLATE_MODAL.with_borrow_mut(|slot| slot.take());
            if let Some(st) = taken {
               let lang = find_by_code(&st.selected)
                  .or_else(|| find_by_code(DEFAULT_LANG_CODE))
                  .unwrap();
               save_last_target_lang(lang.code);
               apply_language_globally();
               toast(&format!("{} {}", t().toast_lang_updated, lang.display_label()));
            }
         },
         (Hook::CustomDialog, UiEvent::Dismissed) | (Hook::CustomCancel, UiEvent::Press) => {
            CUSTOM_MODAL.with_borrow_mut(|slot| *slot = None);
         },
         (Hook::CustomBinInput, UiEvent::Input(val)) => {
            CUSTOM_MODAL.with_borrow_mut(|slot| {
               if let Some(st) = slot.as_mut() {
                  st.bin = val;
               }
            });
         },
         (Hook::CustomArgsInput, UiEvent::Input(val)) => {
            CUSTOM_MODAL.with_borrow_mut(|slot| {
               if let Some(st) = slot.as_mut() {
                  st.args = val;
               }
            });
         },
         (Hook::CustomModeSelect, UiEvent::Input(val)) => {
            CUSTOM_MODAL.with_borrow_mut(|slot| {
               if let Some(st) = slot.as_mut() {
                  st.mode = val;
               }
            });
         },
         (Hook::CustomSave, UiEvent::Press) => {
            let taken = CUSTOM_MODAL.with_borrow_mut(|slot| slot.take());
            if let Some(st) = taken {
               if let Ok(j) = serde_json::to_string(st.bin.trim()) {
                  let _ = storage::set("ai_custom_bin", &j);
               }
               if let Ok(j) = serde_json::to_string(&st.args) {
                  let _ = storage::set("ai_custom_args", &j);
               }
               if let Ok(j) = serde_json::to_string(st.mode.trim()) {
                  let _ = storage::set("ai_exec_mode", &j);
               }
               toast(t().toast_custom_saved);
            }
         },
         (Hook::ReportDialog, UiEvent::Dismissed) | (Hook::ReportClose, UiEvent::Press) => {
            REPORT_MODAL.with_borrow_mut(|slot| *slot = None);
         },
         (Hook::ReportTabSelect, UiEvent::Input(tab_id)) => {
            REPORT_MODAL.with_borrow_mut(|slot| {
               if let Some(st) = slot.as_mut() {
                  st.selected_tab = tab_id.clone();
                  if let Some(t_node) = st.tabs_node.as_ref() {
                     let _ = t_node.update_tabs(&Select {
                        entries: st.tab_entries.clone(),
                        selected: Some(tab_id.clone()),
                     });
                  }
                  populate_report_content(
                     &st.content_col,
                     &st.sections,
                     &st.media,
                     &st.selected_tab,
                     &mut st.links,
                     &mut st.content_children,
                  );
               }
            });
         },
         (Hook::ReportRegenerate, UiEvent::Press) => {
            let cid = REPORT_MODAL.with_borrow_mut(|slot| slot.take().and_then(|st| st.channel_id));
            if let Some(channel_id) = cid {
               start_channel_digest(channel_id).await;
            }
         },
         (Hook::ReportCopy, UiEvent::Press) => {
            REPORT_MODAL.with_borrow(|slot| {
               if let Some(st) = slot.as_ref() {
                  let portable = expand_media_tokens(&st.body, &st.media);
                  copy(&portable);
                  toast(t().btn_copy);
               }
            });
         },
         (Hook::ReportLink(idx), UiEvent::Press) => {
            let target = REPORT_MODAL.with_borrow(|slot| {
               slot.as_ref().and_then(|st| st.links.get(usize::from(idx)).cloned())
            });
            if let Some((u, is_image)) = target {
               if is_image {
                  if open_image(&u).is_err() {
                     let _ = open_url(&u);
                  }
               } else {
                  let _ = open_url(&u);
               }
            }
         },
         (Hook::HeaderDigestBtn, UiEvent::Press) => {
            if let Some(cid) = current_place().channel.map(|c| c.to_string()) {
               handle_channel_digest_trigger(cid).await;
            }
         },
         (Hook::PanelOpenPrimary, UiEvent::Press) => {
            let cid = PANEL_PRIMARY_CHANNEL.with_borrow(|s| s.clone());
            if let Some(channel_id) = cid {
               handle_channel_digest_trigger(channel_id).await;
            }
         },
         (Hook::PanelCancelPrimary, UiEvent::Press) => {
            let cid = PANEL_PRIMARY_CHANNEL.with_borrow(|s| s.clone());
            if let Some(channel_id) = cid {
               cancel_channel_digest(&channel_id).await;
            }
         },
         (Hook::PanelRetryPrimary, UiEvent::Press) => {
            let cid = PANEL_PRIMARY_CHANNEL.with_borrow(|s| s.clone());
            if let Some(channel_id) = cid {
               start_channel_digest(channel_id).await;
            }
         },
         (Hook::PanelDismissPrimary, UiEvent::Press) => {
            let cid = PANEL_PRIMARY_CHANNEL.with_borrow(|s| s.clone());
            if let Some(channel_id) = cid {
               dismiss_channel_digest(&channel_id);
            }
         },
         (Hook::PanelOpenCenter, UiEvent::Press) => {
            open_digest_center_dialog();
         },
         (Hook::StatusDialog, UiEvent::Dismissed) | (Hook::StatusClose, UiEvent::Press) => {
            STATUS_MODAL.with_borrow_mut(|slot| *slot = None);
         },
         (Hook::StatusCancel, UiEvent::Press) => {
            let cid = STATUS_MODAL.with_borrow(|slot| slot.as_ref().map(|s| s.channel_id.clone()));
            if let Some(channel_id) = cid {
               cancel_channel_digest(&channel_id).await;
            }
         },
         (Hook::StatusRetry, UiEvent::Press) => {
            let cid = STATUS_MODAL.with_borrow_mut(|slot| slot.take().map(|s| s.channel_id));
            if let Some(channel_id) = cid {
               start_channel_digest(channel_id).await;
            }
         },
         (Hook::StatusDismiss, UiEvent::Press) => {
            let cid = STATUS_MODAL.with_borrow(|slot| slot.as_ref().map(|s| s.channel_id.clone()));
            if let Some(channel_id) = cid {
               dismiss_channel_digest(&channel_id);
            }
         },
         (Hook::CenterDialog, UiEvent::Dismissed) | (Hook::CenterClose, UiEvent::Press) => {
            CENTER_MODAL.with_borrow_mut(|slot| *slot = None);
         },
         (Hook::CenterAction(idx), UiEvent::Press) => {
            let act = CENTER_MODAL.with_borrow(|slot| {
               slot.as_ref().and_then(|st| st.actions.get(usize::from(idx)).cloned())
            });
            if let Some(action) = act {
               match action {
                  CenterActionKind::Open(cid) => {
                     CENTER_MODAL.with_borrow_mut(|slot| *slot = None);
                     handle_channel_digest_trigger(cid).await;
                  },
                  CenterActionKind::Cancel(cid) => {
                     cancel_channel_digest(&cid).await;
                     open_digest_center_dialog();
                  },
                  CenterActionKind::Retry(cid) => {
                     CENTER_MODAL.with_borrow_mut(|slot| *slot = None);
                     start_channel_digest(cid).await;
                  },
                  CenterActionKind::Dismiss(cid) => {
                     dismiss_channel_digest(&cid);
                     open_digest_center_dialog();
                  },
               }
            }
         },
         (Hook::ChatToggleBtn, UiEvent::Press) | (Hook::ChatShortcut, UiEvent::Press) => {
            toggle_or_open_chat_panel().await;
         },
         (Hook::ChatPanel, UiEvent::Dismissed) => {
            ensure_chat_state(|st| st.panel = None);
         },
         (Hook::ChatScopeSelect, UiEvent::Input(val)) => {
            let new_scope = if val == "global" { "global" } else { "channel" };
            let (new_key, new_label) = resolve_active_chat_scope(new_scope).await;
            let loaded = load_chat_history(&new_key).await;
            ensure_chat_state(|st| {
               st.scope = new_scope.to_owned();
               st.scope_key = new_key;
               st.location_label = new_label;
               st.turns = loaded;
            });
            render_chat_panel_contents();
         },
         (Hook::ChatContextToggle, UiEvent::Press) => {
            ensure_chat_state(|st| st.include_context = !st.include_context);
            render_chat_panel_contents();
         },
         (Hook::ChatClear, UiEvent::Press) => {
            let scope_key = ensure_chat_state(|st| {
               st.turns.clear();
               st.scope_key.clone()
            });
            let _ = bridge_request(
               http::Method::Delete,
               &format!("/discord/ai-chats/{}", url_encode(&scope_key)),
               None,
            )
            .await;
            render_chat_panel_contents();
            toast(ct().cleared_toast);
         },
         (Hook::ChatInput, UiEvent::Input(val)) => {
            ensure_chat_state(|st| st.input_text = val);
         },
         (Hook::ChatInput, UiEvent::Submit(val)) => {
            send_chat_message(Some(val)).await;
         },
         (Hook::ChatSend, UiEvent::Press) => {
            send_chat_message(None).await;
         },
         (Hook::ChatMsgAction(idx), UiEvent::Press) => {
            let act = ensure_chat_state(|st| st.msg_actions.get(usize::from(idx)).cloned());
            if let Some(action) = act {
               match action {
                  ChatMsgActionKind::Copy(text) => {
                     copy(&text);
                     toast(t().btn_copy);
                  },
                  ChatMsgActionKind::Insert(text) => {
                     if insert_composer(&text).is_ok() {
                        toast(ct().inserted_toast);
                     } else {
                        copy(&text);
                        toast(t().btn_copy);
                     }
                  },
                  ChatMsgActionKind::ConfirmAction(t_idx, a_idx) => {
                     execute_confirmed_chat_action(t_idx, a_idx).await;
                  },
                  ChatMsgActionKind::CancelAction(t_idx, a_idx) => {
                     ensure_chat_state(|st| {
                        if let Some(turn) = st.turns.get_mut(t_idx) {
                           if let Some((_, status)) = turn.actions.get_mut(a_idx) {
                              *status = ChatActionStatus::Cancelled;
                           }
                        }
                     });
                     render_chat_panel_contents();
                  },
               }
            }
         },
         _ => {},
      }
   }

   fn render(tag: Hook, id: Snowflake) -> Option<Rendered> {
      if tag == Hook::ChannelDecorate {
         return render_channel_decoration(id);
      }
      NOTES.with_borrow(|notes| {
         notes.iter().find(|(k, _)| *k == id).map(|(_, text)| Rendered {
            pieces: vec![Piece {
               text: text.clone(),
               color: None,
               icons: vec![],
            }],
            tint: None,
         })
      })
   }

   async fn message_action(tag: Hook, child: Option<u32>, message: &Message) {
      let id_num = message.id();
      let channel = message.channel().map(|s| s.to_string());
      let guild = message.guild().map(|s| s.to_string());
      let author = message.author().and_then(|u| u.id().map(|s| s.to_string()));
      let content = message.content().unwrap_or_default();

      let ui = t();
      let lang = active_language();

      if tag == Hook::SummarizeButton {
         let Some(mid) = id_num else {
            return;
         };
         let prompt = build_summary_prompt(&content, lang);
         submit_ai_task(
            mid,
            channel,
            guild,
            author,
            content,
            prompt,
            ui.label_summary,
            ui.pending_summarizing,
         )
         .await;
         return;
      }

      if tag == Hook::TranslateButton {
         let Some(mid) = id_num else {
            return;
         };
         let prompt = build_translate_prompt(lang);
         submit_ai_task(
            mid,
            channel,
            guild,
            author,
            content,
            prompt,
            &format!("{} ({})", ui.label_translation, lang.native),
            &format!("{} {}...", ui.pending_translating, lang.native),
         )
         .await;
         return;
      }

      if tag == Hook::AiButton || tag == Hook::MsgAction {
         let Some(mid) = id_num else {
            return;
         };
         let idx = if tag == Hook::MsgAction {
            let Some(c) = child else {
               return;
            };
            c
         } else {
            let picked = choose(
               Some(ui.ask_title.into()),
               Some(ui.ask_sub.into()),
               vec![
                  icon_choice(&format!("{} {}", ui.ask_opt_translate_prefix, lang.native), "Language"),
                  icon_choice(ui.ask_opt_summarize, "ListBullets"),
                  icon_choice(ui.ask_opt_explain, "Book"),
               ],
            )
            .await;
            let Some(i) = picked else {
               return;
            };
            i
         };
         let (prompt, suffix, pending) = match idx {
            0 => (
               build_translate_prompt(lang),
               format!("{} ({})", ui.label_translation, lang.native),
               format!("{} {}...", ui.pending_translating, lang.native),
            ),
            1 => (
               build_summary_prompt(&content, lang),
               ui.label_summary.to_owned(),
               ui.pending_summarizing.to_owned(),
            ),
            _ => (
               build_explain_prompt(lang),
               ui.label_explanation.to_owned(),
               ui.pending_explaining.to_owned(),
            ),
         };
         submit_ai_task(mid, channel, guild, author, content, prompt, &suffix, &pending).await;
      }
   }

   async fn menu_action(tag: Hook, _child: Option<u32>, _target: MenuTarget, id: Snowflake) {
      if tag == Hook::ChannelMenu {
         handle_channel_digest_trigger(id.to_string()).await;
      } else if tag == Hook::UserMenu {
         match resolve_dm_channel(&id.to_string()).await {
            Ok(cid) => handle_channel_digest_trigger(cid).await,
            Err(e) => toast(truncate_utf8(&e, 140)),
         }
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
   let base = opts.bridge_url.trim().trim_end_matches('/');
   if !is_loopback_url(base) {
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
      return Ok("No queued messages.".into());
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
         let text = item
            .get("body")
            .and_then(|b| b.as_str().or_else(|| b.get("text").and_then(|v| v.as_str())))
            .unwrap_or(path);
         toast(text);
         serde_json::json!({ "ok": true })
      },
      "NOTIFY" => {
         let title = item.get("body").and_then(|b| b.get("title")).and_then(|v| v.as_str()).unwrap_or("discord-mcp");
         let body = item.get("body").and_then(|b| b.get("body")).and_then(|v| v.as_str()).map(String::from);
         let sticky = item.get("body").and_then(|b| b.get("sticky")).and_then(|v| v.as_bool()).unwrap_or(false);
         notify(title, body.as_deref(), sticky);
         serde_json::json!({ "ok": true })
      },
      "COPY" | "CLIPBOARD_COPY" => {
         let text = item
            .get("body")
            .and_then(|b| b.as_str().or_else(|| b.get("text").and_then(|v| v.as_str())))
            .unwrap_or(path);
         copy(text);
         serde_json::json!({ "ok": true })
      },
      "OPEN_URL" => {
         let url = item
            .get("body")
            .and_then(|b| b.as_str().or_else(|| b.get("url").and_then(|v| v.as_str())))
            .unwrap_or(path);
         match open_url(url) {
            Ok(()) => serde_json::json!({ "ok": true }),
            Err(e) => serde_json::json!({ "ok": false, "error": e.name() }),
         }
      },
      "INSERT_COMPOSER" => {
         let text = item
            .get("body")
            .and_then(|b| b.as_str().or_else(|| b.get("text").and_then(|v| v.as_str())))
            .unwrap_or(path);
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
         let query = item
            .get("body")
            .and_then(|b| b.get("query").and_then(|q| q.as_str()))
            .unwrap_or(path);
         if query.is_empty() || query == "/sql" {
            return serde_json::json!({ "ok": false, "error": "Missing SQL query" });
         }
         let args: Vec<String> = item
            .get("body")
            .and_then(|b| b.get("args").and_then(|a| a.as_array()).or_else(|| b.as_array()))
            .map(|arr| {
               arr.iter()
                  .map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))
                  .collect()
            })
            .unwrap_or_default();
         match stores::sql(query.to_string(), args).await {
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
      "SHOW_MESSAGE_NOTE" => {
         let mid_str = item
            .get("body")
            .and_then(|b| b.get("message_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
         let text = item
            .get("body")
            .and_then(|b| b.get("text"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
         match mid_str.parse::<u64>() {
            Ok(mid) if !text.is_empty() => {
               set_note(mid, text.to_owned());
               serde_json::json!({ "ok": true, "message_id": mid_str })
            },
            _ => serde_json::json!({ "ok": false, "error": "Invalid message_id or empty text" }),
         }
      },
      "CLEAR_MESSAGE_NOTE" => {
         let mid_str = item
            .get("body")
            .and_then(|b| b.get("message_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
         match mid_str.parse::<u64>() {
            Ok(mid) => {
               clear_note(mid);
               serde_json::json!({ "ok": true, "message_id": mid_str })
            },
            _ => serde_json::json!({ "ok": false, "error": "Invalid message_id" }),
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
