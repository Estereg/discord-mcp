use std::cell::RefCell;

mod i18n;
mod i18n_extra;
mod languages;
mod util;
use languages::{
   DEFAULT_LANG_CODE,
   Language,
   build_channel_digest_prompt,
   build_explain_prompt,
   build_summary_prompt,
   build_translate_prompt,
   filter_languages,
   find_by_code,
};
use util::{
   collect_mention_ids,
   encode_base64,
   extract_links,
   friendly_link_label,
   is_channel_blocked,
   is_loopback_url,
   media_preview_url,
   normalize_url_key,
   resolve_discord_syntax,
   split_bold_lead,
   strip_bare_urls,
   strip_inline_markdown,
   truncate_utf8,
   url_encode,
};

use sunbird::plugin::{
   appearance,
   discord,
   discord_write,
   entities::{Message, StickerFormat},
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
      Button,
      ButtonStyle,
      Choice,
      Component,
      Decorator,
      Dialog,
      DialogSize,
      Image,
      Input,
      InputStyle,
      MenuAction,
      MenuTarget,
      MessageAction,
      Mounted,
      Node,
      Piece,
      Rendered,
      Select,
      SelectEntry,
      Space,
      Stack,
      Text,
      TextStyle,
      add_menu_action,
      add_message_action,
      add_message_button,
      choose,
      copy,
      current_place,
      decorate,
      insert_composer,
      notify,
      open_dialog,
      open_url,
      toast,
   },
};
use sunbird_sdk::Decoration;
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
   actions
}

fn apply_language_globally() {
   define_settings_page();
   HELD.with(|h| {
      if let Some(held) = h.borrow_mut().as_mut() {
         held._actions = register_ui_actions();
      }
   });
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
   ReportLink(u16),
}

const REPORT_LINK_BASE: u32 = 1000;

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
         _ => Err(()),
      }
   }
}

struct DiscordMcp;

struct Held {
   _subs: Vec<gateway::Subscription>,
   _actions: Vec<Action>,
   looks: Vec<appearance::Look>,
   tweaks: Vec<(String, tweaks::Held)>,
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
   _mounted: Mounted,
   body:     String,
   links:    Vec<String>,
}

const MAX_NOTES: usize = 120;

thread_local! {
   static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
   static NOTES: RefCell<Vec<(Snowflake, String)>> = const { RefCell::new(Vec::new()) };
   static DECORATOR: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static TRANSLATE_MODAL: RefCell<Option<TranslateModalState>> = const { RefCell::new(None) };
   static CUSTOM_MODAL: RefCell<Option<CustomModalState>> = const { RefCell::new(None) };
   static REPORT_MODAL: RefCell<Option<ReportModalState>> = const { RefCell::new(None) };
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

fn push_report_text(root: &Node, value: String, style: TextStyle) {
   if value.is_empty() {
      return;
   }
   if let Ok(n) = Node::create(
      Hook::ReportDialog.into(),
      &Component::Text(Text { value, style, color: None }),
   ) {
      root.insert(&n, None);
   }
}

fn push_report_link(root: &Node, links: &mut Vec<String>, label: String, url: String) {
   let key = normalize_url_key(&url);
   if links.iter().any(|existing| normalize_url_key(existing) == key) {
      return;
   }
   if let Some((preview_url, width, height)) = media_preview_url(&url) {
      if let Ok(img) = Node::create(
         Hook::ReportDialog.into(),
         &Component::Image(Image {
            url: preview_url,
            width,
            height,
         }),
      ) {
         root.insert(&img, None);
      }
   }
   if links.len() >= 512 {
      push_report_text(root, label, TextStyle::Muted);
      return;
   }
   let idx = links.len() as u16;
   let display_label = if label.starts_with("http://") || label.starts_with("https://") {
      friendly_link_label(&label)
   } else {
      label
   };
   links.push(url);
   if let Ok(btn) = Node::create(
      Hook::ReportLink(idx).into(),
      &Component::Button(Button {
         label: display_label,
         icon: Some(Icon::Mana("BrowserLink".to_owned())),
         style: ButtonStyle::Ghost,
         active: false,
         disabled: false,
      }),
   ) {
      root.insert(&btn, None);
   }
}

#[derive(Default)]
struct ResolvedEntities {
   users:    Vec<(String, String)>,
   channels: Vec<(String, String)>,
   roles:    Vec<(String, String)>,
}

fn render_markdown_to_nodes(
   root: &Node,
   body: &str,
   entities: &ResolvedEntities,
   links: &mut Vec<String>,
) {
   let now_ms = host::now();
   let now_secs = (now_ms / 1000) as i64;
   let offset_secs = i64::from(host::local_offset(now_ms).unwrap_or(0));
   let normalized = resolve_discord_syntax(
      body,
      &entities.users,
      &entities.channels,
      &entities.roles,
      offset_secs,
      now_secs,
   );

   let mut in_code = false;
   let mut in_multiline_quote = false;
   let mut code_buf = String::new();
   let mut plain_buf = String::new();
   let mut has_content = false;

   let flush_plain = |buf: &mut String, has_content: &mut bool| {
      let trimmed = buf.trim();
      if !trimmed.is_empty() {
         push_report_text(root, trimmed.to_owned(), TextStyle::Body);
         *has_content = true;
      }
      buf.clear();
   };

   for raw_line in normalized.lines() {
      let trimmed = raw_line.trim();

      if trimmed.starts_with("```") {
         flush_plain(&mut plain_buf, &mut has_content);
         if in_code {
            let code = code_buf.trim_end().to_owned();
            if !code.is_empty() {
               push_report_text(root, code, TextStyle::Code);
               has_content = true;
            }
            code_buf.clear();
            in_code = false;
         } else {
            in_code = true;
         }
         continue;
      }

      if in_code {
         if !code_buf.is_empty() {
            code_buf.push('\n');
         }
         code_buf.push_str(raw_line);
         continue;
      }

      if in_multiline_quote {
         flush_plain(&mut plain_buf, &mut has_content);
         let clean = strip_inline_markdown(trimmed);
         push_report_text(root, format!("│ {clean}"), TextStyle::Muted);
         for (lbl, u) in extract_links(trimmed) {
            push_report_link(root, links, lbl, u);
         }
         has_content = true;
         continue;
      }

      if trimmed.is_empty() {
         flush_plain(&mut plain_buf, &mut has_content);
         continue;
      }

      if trimmed == "---" || trimmed == "***" || trimmed == "___" {
         flush_plain(&mut plain_buf, &mut has_content);
         if has_content {
            if let Ok(div) = Node::create(Hook::ReportDialog.into(), &Component::Divider) {
               root.insert(&div, None);
            }
         }
         continue;
      }

      // Standalone URL line -> inline preview (if image/GIF/video) + clickable button
      if (trimmed.starts_with("https://") || trimmed.starts_with("http://")) && !trimmed.contains(' ') {
         flush_plain(&mut plain_buf, &mut has_content);
         let url = trimmed
            .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ')' | '>'))
            .to_owned();
         push_report_link(root, links, friendly_link_label(&url), url);
         has_content = true;
         continue;
      }

      // Discord subtext (`-# small muted line`)
      if let Some(sub_raw) = trimmed.strip_prefix("-# ") {
         flush_plain(&mut plain_buf, &mut has_content);
         let clean = strip_inline_markdown(sub_raw.trim());
         push_report_text(root, clean, TextStyle::Label);
         for (lbl, u) in extract_links(sub_raw) {
            push_report_link(root, links, lbl, u);
         }
         has_content = true;
         continue;
      }

      // Multi-line blockquote (`>>> ...`)
      if let Some(quote_raw) = trimmed.strip_prefix(">>> ") {
         flush_plain(&mut plain_buf, &mut has_content);
         in_multiline_quote = true;
         let clean = strip_inline_markdown(quote_raw.trim());
         push_report_text(root, format!("│ {clean}"), TextStyle::Muted);
         for (lbl, u) in extract_links(quote_raw) {
            push_report_link(root, links, lbl, u);
         }
         has_content = true;
         continue;
      }

      // Markdown headings: #, ##, ###, ####
      if let Some(heading_raw) = trimmed
         .strip_prefix("#### ")
         .or_else(|| trimmed.strip_prefix("### "))
         .or_else(|| trimmed.strip_prefix("## "))
         .or_else(|| trimmed.strip_prefix("# "))
      {
         flush_plain(&mut plain_buf, &mut has_content);
         if has_content {
            if let Ok(div) = Node::create(Hook::ReportDialog.into(), &Component::Divider) {
               root.insert(&div, None);
            }
         }
         let clean = strip_inline_markdown(heading_raw.trim());
         push_report_text(root, clean, TextStyle::Heading);
         has_content = true;
         continue;
      }

      // Single-line blockquote (`> ...`)
      if let Some(quote_raw) = trimmed.strip_prefix("> ") {
         flush_plain(&mut plain_buf, &mut has_content);
         let clean = strip_inline_markdown(quote_raw.trim());
         push_report_text(root, format!("│ {clean}"), TextStyle::Muted);
         for (lbl, u) in extract_links(quote_raw) {
            push_report_link(root, links, lbl, u);
         }
         has_content = true;
         continue;
      }

      // Indented sub-bullet (`  - ...` or `  * ...`)
      let leading_spaces = raw_line.len() - raw_line.trim_start().len();
      if leading_spaces >= 2 {
         if let Some(sub_raw) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            flush_plain(&mut plain_buf, &mut has_content);
            let item_links = extract_links(sub_raw);
            let clean = strip_inline_markdown(sub_raw.trim());
            let clean_no_urls = if item_links.is_empty() {
               clean.clone()
            } else {
               strip_bare_urls(&clean)
            };
            if item_links.len() == 1 && (clean_no_urls.is_empty() || clean_no_urls == item_links[0].0) {
               push_report_link(root, links, item_links[0].0.clone(), item_links[0].1.clone());
            } else {
               if !clean_no_urls.is_empty() {
                  push_report_text(root, format!("    ◦ {clean_no_urls}"), TextStyle::Muted);
               }
               for (lbl, u) in item_links {
                  push_report_link(root, links, lbl, u);
               }
            }
            has_content = true;
            continue;
         }
      }

      // Top-level bullet (`- ...` or `* ...` or `• ...`)
      if let Some(item_raw) = trimmed
         .strip_prefix("- ")
         .or_else(|| trimmed.strip_prefix("* "))
         .or_else(|| trimmed.strip_prefix("• "))
      {
         flush_plain(&mut plain_buf, &mut has_content);
         let item_links = extract_links(item_raw);
         let (lead, rest) = split_bold_lead(item_raw);
         let rest_no_urls = if item_links.is_empty() {
            rest.clone()
         } else {
            strip_bare_urls(&rest)
         };
         if let Some(title) = lead {
            if item_links.len() == 1 && (rest_no_urls.is_empty() || rest_no_urls == item_links[0].0) {
               push_report_link(root, links, title, item_links[0].1.clone());
            } else {
               push_report_text(root, format!("• {title}"), TextStyle::Body);
               if !rest_no_urls.is_empty() {
                  push_report_text(root, format!("  {rest_no_urls}"), TextStyle::Muted);
               }
               for (lbl, u) in item_links {
                  push_report_link(root, links, lbl, u);
               }
            }
         } else if item_links.len() == 1 && (rest_no_urls.is_empty() || rest_no_urls == item_links[0].0) {
            push_report_link(root, links, item_links[0].0.clone(), item_links[0].1.clone());
         } else {
            if !rest_no_urls.is_empty() {
               push_report_text(root, format!("• {rest_no_urls}"), TextStyle::Body);
            }
            for (lbl, u) in item_links {
               push_report_link(root, links, lbl, u);
            }
         }
         has_content = true;
         continue;
      }

      // Numbered list (`1. ...` or indented `  1. ...`)
      if let Some((num_part, item_raw)) = trimmed.split_once(". ") {
         if !num_part.is_empty() && num_part.len() <= 3 && num_part.bytes().all(|b| b.is_ascii_digit()) {
            flush_plain(&mut plain_buf, &mut has_content);
            let indent = if leading_spaces >= 2 { "   " } else { "" };
            let item_links = extract_links(item_raw);
            let (lead, rest) = split_bold_lead(item_raw);
            if let Some(title) = lead {
               push_report_text(root, format!("{indent}{num_part}. {title}"), TextStyle::Body);
               if !rest.is_empty() {
                  push_report_text(root, format!("{indent}   {rest}"), TextStyle::Muted);
               }
            } else {
               push_report_text(root, format!("{indent}{num_part}. {rest}"), TextStyle::Body);
            }
            for (lbl, u) in item_links {
               push_report_link(root, links, lbl, u);
            }
            has_content = true;
            continue;
         }
      }

      // Plain line that may contain inline links
      let line_links = extract_links(trimmed);
      if !line_links.is_empty() {
         flush_plain(&mut plain_buf, &mut has_content);
         let clean = strip_inline_markdown(trimmed);
         if line_links.len() == 1 && (clean == line_links[0].0 || clean == line_links[0].1) {
            push_report_link(root, links, line_links[0].0.clone(), line_links[0].1.clone());
         } else {
            push_report_text(root, clean, TextStyle::Body);
            for (lbl, u) in line_links {
               push_report_link(root, links, lbl, u);
            }
         }
         has_content = true;
         continue;
      }

      if !plain_buf.is_empty() {
         plain_buf.push('\n');
      }
      plain_buf.push_str(&strip_inline_markdown(trimmed));
   }

   if in_code && !code_buf.trim().is_empty() {
      push_report_text(root, code_buf.trim_end().to_owned(), TextStyle::Code);
   }
   flush_plain(&mut plain_buf, &mut has_content);
}

fn open_report_dialog(title: String, subtitle: String, body: String, entities: &ResolvedEntities) {
   let ui = t();
   let Ok(root) = Node::create(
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
   render_markdown_to_nodes(&root, &body, entities, &mut links);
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
            links,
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
      let mut text = m
         .get("content")
         .and_then(|v| v.as_str())
         .unwrap_or("")
         .to_owned();

      // Embeds (title, description, url, image/thumbnail, fields)
      if let Some(embeds) = m.get("embeds").and_then(|v| v.as_array()) {
         for e in embeds.iter().take(2) {
            for k in ["title", "description", "url"] {
               if let Some(s) = e.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                  text.push(' ');
                  text.push_str(s);
               }
            }
            for media_key in ["image", "thumbnail"] {
               if let Some(u) = e
                  .get(media_key)
                  .and_then(|obj| {
                     obj.get("proxy_url")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .or_else(|| obj.get("url").and_then(|v| v.as_str()).filter(|s| !s.is_empty()))
                  })
               {
                  text.push(' ');
                  text.push_str(u);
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

      // Attachments (filename + url)
      if let Some(atts) = m.get("attachments").and_then(|v| v.as_array()) {
         for att in atts.iter().take(3) {
            let fname = att.get("filename").and_then(|v| v.as_str()).unwrap_or("");
            let furl = att.get("url").and_then(|v| v.as_str()).unwrap_or("");
            if !fname.is_empty() {
               text.push_str(&format!(" [Attachment: {fname}]"));
            }
            if !furl.is_empty() {
               text.push(' ');
               text.push_str(furl);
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

      // Stickers (include CDN image URL for PNG/APNG/WebP/GIF; Lottie format_type=3 stays name-only)
      if let Some(stickers) = m.get("sticker_items").and_then(|v| v.as_array()) {
         for st in stickers.iter().take(2) {
            let sn = st.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let sid = st.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let fmt = st.get("format_type").and_then(|v| v.as_u64()).unwrap_or(0);
            if !sn.is_empty() {
               text.push_str(&format!(" [Sticker: {sn}]"));
            }
            if !sid.is_empty() && fmt != 3 {
               let ext = if fmt == 4 { "gif" } else { "png" };
               text.push_str(&format!(" https://media.discordapp.net/stickers/{sid}.{ext}"));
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

async fn run_channel_ai_brief(channel_id: &str) -> Result<(String, String, ResolvedEntities), String> {
   let ui = t();
   let lang = active_language();
   let opts = Options::load();
   if is_channel_blocked(channel_id, &opts.blocked_digest_channels) {
      return Err(ui.err_channel_blocked.to_owned());
   }
   // Discord permits up to 100 messages per channel-history request.
   let (msgs, entities) = fetch_channel_messages(channel_id, opts.digest_limit).await?;
   let mut transcript = String::new();
   let mut kept = 0usize;
   for (date, author, text) in &msgs {
      let trimmed = text.trim();
      if trimmed.is_empty() {
         continue;
      }
      let line = format!("[{date}] {author}: {}\n", truncate_utf8(trimmed, 2_000));
      if transcript.len() + line.len() > 64_000 {
         break;
      }
      transcript.push_str(&line);
      kept += 1;
   }
   if kept == 0 {
      return Err(ui.err_no_messages.to_owned());
   }
   toast(ui.pending_digest);
   let prompt = build_channel_digest_prompt(lang);
   let payload = serde_json::json!({
      "show_note": false,
      "message_id": "",
      "channel_id": channel_id,
      "prompt": prompt,
      "original_content": transcript,
      "provider": opts.ai_provider.trim(),
      "default_model": opts.ai_model.trim(),
      "custom_bin": opts.ai_custom_bin.trim(),
      "custom_args": opts.ai_custom_args,
      "exec_mode": opts.ai_exec_mode.trim(),
   });
   let raw = bridge_request(http::Method::Post, "/discord/ai-tasks", Some(&payload.to_string())).await?;
   let val: serde_json::Value = serde_json::from_str(&raw).map_err(|e| format!("JSON: {e}"))?;
   let task_id = val
      .get("task")
      .and_then(|t| t.get("id"))
      .and_then(|v| v.as_str())
      .ok_or_else(|| "Missing task id from bridge".to_owned())?
      .to_owned();

   let poll_path = format!("/discord/ai-tasks/{}", url_encode(&task_id));
   for _ in 0..120 {
      host::sleep(1000).await;
      let status_raw = bridge_request(http::Method::Get, &poll_path, None).await?;
      let status_val: serde_json::Value =
         serde_json::from_str(&status_raw).map_err(|e| format!("JSON: {e}"))?;
      let task = status_val.get("task").unwrap_or(&status_val);
      match task.get("status").and_then(|v| v.as_str()).unwrap_or("") {
         "done" => {
            let provider = task.get("provider").and_then(|v| v.as_str()).unwrap_or("AI").to_owned();
            let text = task.get("result").and_then(|v| v.as_str()).unwrap_or("").to_owned();
            let sub = format!("{provider} · {kept} msgs");
            return Ok((sub, text, entities));
         },
         "error" => {
            let err = task.get("error").and_then(|v| v.as_str()).unwrap_or("AI task failed");
            return Err(err.to_owned());
         },
         _ => {},
      }
   }
   Err("AI task timed out waiting for result".to_owned())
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

fn collect_message_image_urls(message: &Message) -> Vec<String> {
   let mut out = Vec::new();
   let mut push = |u: String| {
      if out.len() < 4 && !u.is_empty() && !out.iter().any(|x| x == &u) {
         out.push(u);
      }
   };
   for att in message.attachments() {
      let ct = att.content_type().unwrap_or_default();
      let url = att.proxy_url().or_else(|| att.url()).unwrap_or_default();
      if ct.starts_with("image/") {
         push(url);
      } else if let Some((preview, _, _)) = media_preview_url(&url) {
         push(preview);
      }
   }
   for emb in message.embeds() {
      if let Some(m) = emb.image() {
         if let Some(u) = m.proxy_url().or_else(|| m.url()) {
            push(u);
         }
      } else if let Some(m) = emb.thumbnail() {
         if let Some(u) = m.proxy_url().or_else(|| m.url()) {
            push(u);
         }
      }
   }
   for st in message.sticker_items() {
      match st.format {
         StickerFormat::Png | StickerFormat::Apng => {
            push(format!("https://media.discordapp.net/stickers/{}.png", st.id));
         },
         StickerFormat::Gif => {
            push(format!("https://media.discordapp.net/stickers/{}.gif", st.id));
         },
         StickerFormat::Lottie => {},
      }
   }
   for snap in message.snapshots() {
      for u in collect_message_image_urls(&snap) {
         push(u);
      }
   }
   out
}

async fn submit_ai_task(
   mid: Snowflake,
   channel: Option<String>,
   guild: Option<String>,
   author: Option<String>,
   content: String,
   image_urls: Vec<String>,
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
      "image_urls": image_urls,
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
   open_report_dialog(ui.s_status_title.to_owned(), sub, body, &ResolvedEntities::default());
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

      HELD.with(|h| {
         *h.borrow_mut() = Some(Held {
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
         let has_media = !collect_message_image_urls(message).is_empty();
         if !has_text && !has_media {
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
         (Hook::ReportCopy, UiEvent::Press) => {
            REPORT_MODAL.with_borrow(|slot| {
               if let Some(st) = slot.as_ref() {
                  copy(&st.body);
                  toast(t().btn_copy);
               }
            });
         },
         (Hook::ReportLink(idx), UiEvent::Press) => {
            let url = REPORT_MODAL.with_borrow(|slot| {
               slot.as_ref().and_then(|st| st.links.get(usize::from(idx)).cloned())
            });
            if let Some(u) = url {
               let _ = open_url(&u);
            }
         },
         _ => {},
      }
   }

   fn render(_tag: Hook, id: Snowflake) -> Option<Rendered> {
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
      let image_urls = collect_message_image_urls(message);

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
            image_urls,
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
            image_urls,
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
            1 => (build_summary_prompt(&content, lang), ui.label_summary.to_owned(), ui.pending_summarizing.to_owned()),
            _ => (build_explain_prompt(lang), ui.label_explanation.to_owned(), ui.pending_explaining.to_owned()),
         };
         submit_ai_task(mid, channel, guild, author, content, image_urls, prompt, &suffix, &pending).await;
      }
   }

   async fn menu_action(tag: Hook, _child: Option<u32>, _target: MenuTarget, id: Snowflake) {
      let ui = t();
      if tag == Hook::ChannelMenu {
         let cid = id.to_string();
         match run_channel_ai_brief(&cid).await {
            Ok((sub, body, entities)) => open_report_dialog(ui.menu_channel_digest.to_owned(), sub, body, &entities),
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
