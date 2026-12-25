pub fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
   if s.len() <= max_bytes {
      return s;
   }
   let mut end = max_bytes;
   while end > 0 && !s.is_char_boundary(end) {
      end -= 1;
   }
   &s[..end]
}

pub fn url_encode(input: &str) -> String {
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

pub fn encode_base64(input: &[u8]) -> String {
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

pub fn is_loopback_url(url: &str) -> bool {
   let Some(rest) = url.strip_prefix("http://") else {
      return false;
   };
   let authority = rest.split('/').next().unwrap_or("");
   if authority.contains('@') {
      return false;
   }
   let (host, port) = match authority.split_once(':') {
      Some((h, p)) => (h, Some(p)),
      None => (authority, None),
   };
   if host != "127.0.0.1" && host != "localhost" {
      return false;
   }
   match port {
      None => true,
      Some(p) => !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok(),
   }
}

pub fn is_channel_blocked(channel_id: &str, blocked_csv: &str) -> bool {
   let cid = channel_id.trim();
   if cid.is_empty() {
      return false;
   }
   blocked_csv
      .split(|c: char| c == ',' || c.is_whitespace())
      .map(str::trim)
      .any(|id| !id.is_empty() && id == cid)
}

fn format_relative_time(ts: i64, now_secs: i64) -> String {
   let diff = ts - now_secs;
   let abs = diff.unsigned_abs();
   let (n, unit) = if abs < 45 {
      return if diff >= 0 { "in a few seconds".into() } else { "just now".into() };
   } else if abs < 3_600 {
      (abs / 60, "min")
   } else if abs < 86_400 {
      (abs / 3_600, "h")
   } else if abs < 86_400 * 30 {
      (abs / 86_400, "d")
   } else if abs < 86_400 * 365 {
      (abs / (86_400 * 30), "mo")
   } else {
      (abs / (86_400 * 365), "y")
   };
   if diff >= 0 {
      format!("in {n}{unit}")
   } else {
      format!("{n}{unit} ago")
   }
}

/// Format a Discord Unix timestamp (`<t:ts:style>`) supporting all 7 Discord styles
/// (`t`, `T`, `d`, `D`, `f`, `F`, `R`) using Howard Hinnant's civil calendar algorithm.
pub fn format_unix_timestamp(ts: i64, style: Option<char>, local_offset_secs: i64, now_secs: i64) -> String {
   if style == Some('R') && now_secs > 0 {
      return format_relative_time(ts, now_secs);
   }
   let adjusted = ts.saturating_add(local_offset_secs);
   let days = adjusted.div_euclid(86_400);
   let secs_of_day = adjusted.rem_euclid(86_400);
   let hour = secs_of_day / 3_600;
   let minute = (secs_of_day % 3_600) / 60;
   let second = secs_of_day % 60;

   let z = days + 719_468;
   let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
   let doe = (z - era * 146_097) as u64;
   let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
   let y = (yoe as i64) + era * 400;
   let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
   let mp = (5 * doy + 2) / 153;
   let day = doy - (153 * mp + 2) / 5 + 1;
   let month = if mp < 10 { mp + 3 } else { mp - 9 };
   let year = if month <= 2 { y + 1 } else { y };

   const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
   const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
   let m_name = MONTHS.get((month as usize).saturating_sub(1)).copied().unwrap_or("???");
   let w_name = WEEKDAYS[days.rem_euclid(7) as usize];

   match style {
      Some('t') => format!("{hour:02}:{minute:02}"),
      Some('T') => format!("{hour:02}:{minute:02}:{second:02}"),
      Some('d') => format!("{year:04}-{month:02}-{day:02}"),
      Some('D') => format!("{day:02} {m_name} {year:04}"),
      Some('F') => format!("{w_name}, {day:02} {m_name} {year:04} {hour:02}:{minute:02}"),
      _ => format!("{day:02} {m_name} {year:04} {hour:02}:{minute:02}"),
   }
}

/// Resolve all Discord-specific markup (`<@id>`, `<@!id>`, `<#id>`, `<@&id>`, `</cmd:id>`,
/// `<id:...>`, `<t:ts:style>`, `<:emoji:id>`, `<a:emoji:id>`, `<https://...>`, `||spoiler||`).
pub fn resolve_discord_syntax(
   input: &str,
   users: &[(String, String)],
   channels: &[(String, String)],
   roles: &[(String, String)],
   local_offset_secs: i64,
   now_secs: i64,
) -> String {
   let mut out = String::with_capacity(input.len());
   let bytes = input.as_bytes();
   let mut i = 0;

   while i < bytes.len() {
      // ||spoiler||
      if i + 1 < bytes.len() && bytes[i] == b'|' && bytes[i + 1] == b'|' {
         if let Some(end) = input[i + 2..].find("||") {
            let inner = &input[i + 2..i + 2 + end];
            out.push_str(&resolve_discord_syntax(inner, users, channels, roles, local_offset_secs, now_secs));
            i = i + 2 + end + 2;
            continue;
         }
      }

      if bytes[i] == b'<' {
         if let Some(close_rel) = input[i + 1..].find('>') {
            let token = &input[i + 1..i + 1 + close_rel];
            // <https://...> or <http://...> (suppressed-embed link)
            if (token.starts_with("https://") || token.starts_with("http://")) && !token.contains(char::is_whitespace) {
               out.push_str(token);
               i = i + 1 + close_rel + 1;
               continue;
            }
            // <t:1771185600:f> or <t:1771185600>
            if let Some(rest) = token.strip_prefix("t:") {
               let (ts_str, style) = match rest.split_once(':') {
                  Some((a, b)) => (a, b.chars().next()),
                  None => (rest, None),
               };
               if let Ok(ts) = ts_str.parse::<i64>() {
                  out.push_str(&format_unix_timestamp(ts, style, local_offset_secs, now_secs));
                  i = i + 1 + close_rel + 1;
                  continue;
               }
            }
            // </command:id> or </group subcommand:id>
            if let Some(rest) = token.strip_prefix('/') {
               if let Some((cmd, id)) = rest.rsplit_once(':') {
                  if !cmd.is_empty() && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                     out.push('/');
                     out.push_str(cmd);
                     i = i + 1 + close_rel + 1;
                     continue;
                  }
               }
            }
            // Guild navigation mentions (<id:customize>, <id:browse>, <id:guide>, <id:linked-roles>, <id:home>)
            if let Some(nav) = token.strip_prefix("id:") {
               let label = match nav {
                  "customize" => Some("#Channels & Roles"),
                  "browse" => Some("#Browse Channels"),
                  "guide" => Some("#Server Guide"),
                  "linked-roles" => Some("#Linked Roles"),
                  "home" => Some("#Home"),
                  _ => None,
               };
               if let Some(l) = label {
                  out.push_str(l);
                  i = i + 1 + close_rel + 1;
                  continue;
               }
            }
            // <@&role_id>
            if let Some(id) = token.strip_prefix("@&") {
               if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                  if let Some((_, name)) = roles.iter().find(|(k, _)| k == id) {
                     out.push('@');
                     out.push_str(name);
                  } else {
                     out.push_str("@role");
                  }
                  i = i + 1 + close_rel + 1;
                  continue;
               }
            }
            // <@user_id> or <@!user_id>
            if let Some(id) = token.strip_prefix("@!").or_else(|| token.strip_prefix('@')) {
               if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                  if let Some((_, name)) = users.iter().find(|(k, _)| k == id) {
                     out.push('@');
                     out.push_str(name);
                  } else {
                     out.push_str("@user");
                  }
                  i = i + 1 + close_rel + 1;
                  continue;
               }
            }
            // <#channel_id>
            if let Some(id) = token.strip_prefix('#') {
               if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                  if let Some((_, name)) = channels.iter().find(|(k, _)| k == id) {
                     out.push('#');
                     out.push_str(name);
                  } else {
                     out.push_str("#channel");
                  }
                  i = i + 1 + close_rel + 1;
                  continue;
               }
            }
            // <:name:id> or <a:name:id>
            if let Some(rest) = token.strip_prefix("a:").or_else(|| token.strip_prefix(':')) {
               if let Some((name, id)) = rest.split_once(':') {
                  if !name.is_empty() && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                     out.push(':');
                     out.push_str(name);
                     out.push(':');
                     i = i + 1 + close_rel + 1;
                     continue;
                  }
               }
            }
         }
      }

      let ch = input[i..].chars().next().unwrap();
      out.push(ch);
      i += ch.len_utf8();
   }
   out
}

/// Collect numeric Discord user, channel, and role IDs referenced in text.
pub fn collect_mention_ids(input: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
   let mut user_ids = Vec::new();
   let mut channel_ids = Vec::new();
   let mut role_ids = Vec::new();
   let mut rest = input;
   while let Some(open) = rest.find('<') {
      rest = &rest[open + 1..];
      let Some(close) = rest.find('>') else { break };
      let token = &rest[..close];
      if let Some(id) = token.strip_prefix("@&") {
         if id.len() >= 15 && id.bytes().all(|b| b.is_ascii_digit()) && !role_ids.iter().any(|r| r == id) {
            role_ids.push(id.to_owned());
         }
      } else if let Some(id) = token.strip_prefix("@!").or_else(|| token.strip_prefix('@')) {
         if id.len() >= 15 && id.bytes().all(|b| b.is_ascii_digit()) && !user_ids.iter().any(|u| u == id) {
            user_ids.push(id.to_owned());
         }
      } else if let Some(id) = token.strip_prefix('#') {
         if id.len() >= 15 && id.bytes().all(|b| b.is_ascii_digit()) && !channel_ids.iter().any(|c| c == id) {
            channel_ids.push(id.to_owned());
         }
      }
      rest = &rest[close + 1..];
   }
   (user_ids, channel_ids, role_ids)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaItem {
   pub id:       u32,
   pub url:      String,
   pub label:    String,
   pub width:    u32,
   pub height:   u32,
   pub is_video: bool,
}

impl MediaItem {
   pub fn to_json(&self) -> serde_json::Value {
      serde_json::json!({
         "id": self.id,
         "url": self.url,
         "label": self.label,
         "width": self.width,
         "height": self.height,
         "is_video": self.is_video,
      })
   }

   pub fn from_json(v: &serde_json::Value) -> Option<Self> {
      let url = v.get("url")?.as_str()?.to_owned();
      if url.is_empty() {
         return None;
      }
      Some(Self {
         id:       v.get("id").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
         label:    v
            .get("label")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| friendly_link_label(&url)),
         url,
         width:    v.get("width").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
         height:   v.get("height").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
         is_video: v.get("is_video").and_then(|x| x.as_bool()).unwrap_or(false),
      })
   }
}

pub fn normalize_url_key(url: &str) -> String {
   let trimmed = url.trim().trim_end_matches('/');
   if let Some((scheme, rest)) = trimmed.split_once("://") {
      match rest.split_once('/') {
         Some((host, path)) => format!("{}://{}/{}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase(), path),
         None => format!("{}://{}", scheme.to_ascii_lowercase(), rest.to_ascii_lowercase()),
      }
   } else {
      trimmed.to_ascii_lowercase()
   }
}

/// Canonical media key ignoring expiring Discord CDN query strings (`?ex=...&is=...&hm=...`)
/// and normalizing `media.discordapp.net` to `cdn.discordapp.com`.
pub fn canonical_media_key(url: &str) -> String {
   let base = url.trim().split(['?', '#']).next().unwrap_or(url).trim_end_matches('/');
   if let Some((scheme, rest)) = base.split_once("://") {
      match rest.split_once('/') {
         Some((host, path)) => {
            let h = host.to_ascii_lowercase();
            let norm_host = if h == "media.discordapp.net" {
               "cdn.discordapp.com"
            } else {
               h.as_str()
            };
            format!("{}://{}/{}", scheme.to_ascii_lowercase(), norm_host, path)
         },
         None => format!("{}://{}", scheme.to_ascii_lowercase(), rest.to_ascii_lowercase()),
      }
   } else {
      base.to_ascii_lowercase()
   }
}

/// Returns true for reaction GIF links (Tenor, Giphy, Klipy, or `.gif` media URLs).
pub fn is_gif_url(url: &str) -> bool {
   let lower = url.trim().to_ascii_lowercase();
   let path = lower.split(['?', '#']).next().unwrap_or(&lower);
   if path.ends_with(".gif") {
      return true;
   }
   let Some((_, rest)) = lower.split_once("://") else {
      return false;
   };
   let (host, tail) = rest.split_once('/').unwrap_or((rest, ""));
   matches!(
      host,
      "tenor.com"
         | "www.tenor.com"
         | "media.tenor.com"
         | "c.tenor.com"
         | "giphy.com"
         | "www.giphy.com"
         | "media.giphy.com"
         | "i.giphy.com"
         | "media0.giphy.com"
         | "media1.giphy.com"
         | "media2.giphy.com"
         | "media3.giphy.com"
         | "media4.giphy.com"
   ) || ((host == "klipy.com" || host == "www.klipy.com") && tail.starts_with("gifs/"))
}

/// Remove bare reaction-GIF URLs (Tenor, Giphy, Klipy, `.gif`) from channel message text.
pub fn strip_gif_urls(input: &str) -> String {
   let mut out_lines = Vec::new();
   for line in input.lines() {
      let mut kept = Vec::new();
      for word in line.split_whitespace() {
         let candidate = word.trim_matches(|c: char| matches!(c, '<' | '>' | '(' | ')' | ',' | ';'));
         if (candidate.starts_with("https://") || candidate.starts_with("http://")) && is_gif_url(candidate) {
            continue;
         }
         kept.push(word);
      }
      let joined = kept.join(" ");
      if !joined.trim().is_empty() {
         out_lines.push(joined);
      }
   }
   out_lines.join("\n")
}

/// Extract clickable `(label, url)` pairs from both `[label](https://...)` Markdown links
/// and bare `http(s)://...` URLs without duplicates or greedy bracket spans.
pub fn extract_links(input: &str) -> Vec<(String, String)> {
   let mut out: Vec<(String, String)> = Vec::new();
   let mut seen_keys: Vec<String> = Vec::new();
   let mut remainder = String::with_capacity(input.len());
   let bytes = input.as_bytes();
   let mut i = 0;

   // First pass: valid Markdown links [label](url) where label has no '[' or ']'
   while i < bytes.len() {
      if bytes[i] == b'[' {
         if let Some(rel_close) = input[i + 1..].find(']') {
            let label_end = i + 1 + rel_close;
            let raw_label = &input[i + 1..label_end];
            if !raw_label.contains('[')
               && !raw_label.contains('\n')
               && bytes.get(label_end + 1) == Some(&b'(')
            {
               let url_start = label_end + 2;
               if let Some(close_par) = input[url_start..].find(')') {
                  let url = input[url_start..url_start + close_par].trim();
                  if (url.starts_with("https://") || url.starts_with("http://"))
                     && !url.contains(char::is_whitespace)
                  {
                     let label = strip_inline_markdown(raw_label);
                     let key = normalize_url_key(url);
                     if !seen_keys.iter().any(|k| k == &key) {
                        seen_keys.push(key);
                        let clean_label = if label.is_empty() {
                           friendly_link_label(url)
                        } else {
                           label
                        };
                        out.push((clean_label, url.to_owned()));
                     }
                     remainder.push(' ');
                     i = url_start + close_par + 1;
                     continue;
                  }
               }
            }
         }
      }
      let ch = input[i..].chars().next().unwrap();
      remainder.push(ch);
      i += ch.len_utf8();
   }

   // Second pass: bare http(s):// URLs from text outside Markdown links
   for word in remainder.split_whitespace() {
      let candidate = word.trim_matches(|c: char| {
         matches!(c, '(' | ')' | '<' | '>' | '[' | ']' | '"' | '\'' | ',' | '.' | ';')
      });
      if candidate.starts_with("https://") || candidate.starts_with("http://") {
         let key = normalize_url_key(candidate);
         if !seen_keys.iter().any(|k| k == &key) {
            seen_keys.push(key);
            out.push((friendly_link_label(candidate), candidate.to_owned()));
         }
      }
   }
   out
}

/// Extract `[media:N]` / `[media:N label]` tokens from a line, returning `(cleaned_line, media_ids)`.
pub fn extract_media_tokens(input: &str) -> (String, Vec<u32>) {
   let mut ids = Vec::new();
   let mut out = String::with_capacity(input.len());
   let bytes = input.as_bytes();
   let mut i = 0;

   while i < bytes.len() {
      if input[i..].starts_with("[media:") {
         if let Some(rel_close) = input[i + 7..].find(']') {
            let inner = &input[i + 7..i + 7 + rel_close];
            let digits: String = inner
               .trim_start()
               .chars()
               .take_while(|c| c.is_ascii_digit())
               .collect();
            if let Ok(id) = digits.parse::<u32>() {
               if id > 0 && !ids.contains(&id) {
                  ids.push(id);
               }
               i = i + 7 + rel_close + 1;
               continue;
            }
         }
      }
      let ch = input[i..].chars().next().unwrap();
      out.push(ch);
      i += ch.len_utf8();
   }

   if ids.is_empty() {
      return (input.to_owned(), ids);
   }

   // Collapse extra spaces and clean empty separator punctuation left behind by stripped tokens.
   let mut cleaned = out.split_whitespace().collect::<Vec<_>>().join(" ");
   // Preserve leading indentation / bullet prefix from original line
   let indent_len = input.len() - input.trim_start().len();
   let indent = &input[..indent_len];
   cleaned = cleaned
      .replace(" ,", ",")
      .replace(" .", ".")
      .replace("()", "")
      .replace("( )", "")
      .replace(", ,", ",")
      .trim()
      .to_owned();
   let lower = cleaned.to_ascii_lowercase();
   let is_orphan_attachment_bullet = matches!(
      lower.trim_start_matches(['-', '*', '•', ' ']).trim_end_matches([':', '.', ',', ' ']),
      "" | "adjunto" | "adjuntos" | "attachment" | "attachments" | "imagen" | "imágenes" | "media"
   );
   if is_orphan_attachment_bullet {
      return (String::new(), ids);
   }
   // Strip trailing orphan "Adjuntos:" / "Attachments:" on a line that still has real content
   for suffix in [" Adjuntos:", " Adjunto:", " Attachments:", " Attachment:", " adjuntos:", " adjunto:"] {
      if let Some(stripped) = cleaned.strip_suffix(suffix) {
         cleaned = stripped.trim_end().to_owned();
      }
   }
   (format!("{indent}{cleaned}"), ids)
}

/// Expand `[media:N]` tokens into standard Markdown links `[label](url)` (used when copying).
pub fn expand_media_tokens(input: &str, media: &[MediaItem]) -> String {
   let mut out = String::with_capacity(input.len());
   let bytes = input.as_bytes();
   let mut i = 0;

   while i < bytes.len() {
      if input[i..].starts_with("[media:") {
         if let Some(rel_close) = input[i + 7..].find(']') {
            let inner = &input[i + 7..i + 7 + rel_close];
            let digits: String = inner
               .trim_start()
               .chars()
               .take_while(|c| c.is_ascii_digit())
               .collect();
            if let Ok(id) = digits.parse::<u32>() {
               if let Some(item) = media.iter().find(|m| m.id == id) {
                  out.push('[');
                  out.push_str(&item.label);
                  out.push_str("](");
                  out.push_str(&item.url);
                  out.push(')');
                  i = i + 7 + rel_close + 1;
                  continue;
               }
            }
         }
      }
      let ch = input[i..].chars().next().unwrap();
      out.push(ch);
      i += ch.len_utf8();
   }
   out
}

pub fn url_path_ext(url: &str) -> String {
   let path = url.split(['?', '#']).next().unwrap_or(url);
   path
      .rsplit('/')
      .next()
      .and_then(|seg| seg.rsplit_once('.'))
      .map(|(_, ext)| ext.to_ascii_lowercase())
      .unwrap_or_default()
}

/// Produce a short, readable button label for a URL (filename for CDN media, clean host/path otherwise).
pub fn friendly_link_label(url: &str) -> String {
   let without_query = url.split(['?', '#']).next().unwrap_or(url);
   let ext = url_path_ext(url);
   let is_video = matches!(ext.as_str(), "mp4" | "mov" | "webm" | "mkv");
   let is_media = is_video || matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "avif");

   if without_query.contains("images-ext-1.discordapp.net/external/")
      || without_query.contains("images-ext-2.discordapp.net/external/")
   {
      if let Some(fname) = without_query.rsplit('/').next().filter(|s| !s.is_empty() && s.contains('.')) {
         let clean = fname.replace("%20", " ");
         if clean.len() <= 36 {
            return clean;
         }
      }
      return "Imagen".to_owned();
   }

   if is_media || without_query.contains("cdn.discordapp.com/") || without_query.contains("media.discordapp.net/") {
      if let Some(fname) = without_query.rsplit('/').next().filter(|s| !s.is_empty()) {
         let clean = fname.replace("%20", " ");
         let short = if clean.chars().count() > 36 {
            let prefix: String = clean.chars().take(33).collect();
            format!("{prefix}…")
         } else {
            clean
         };
         return if is_video {
            format!("▶ {short}")
         } else {
            short
         };
      }
   }
   let stripped = url
      .strip_prefix("https://")
      .or_else(|| url.strip_prefix("http://"))
      .unwrap_or(url)
      .trim_end_matches('/');
   if stripped.len() > 64 {
      format!("{}…", truncate_utf8(stripped, 61))
   } else {
      stripped.to_owned()
   }
}

/// Fit original `(orig_w, orig_h)` proportionally into `(max_w, max_h)` while keeping
/// the aspect ratio exact to within ±0.5px so GPUI never overflows or leaves vertical gaps.
pub fn fit_media_dimensions(orig: (u32, u32), max_w: u32, max_h: u32) -> (u32, u32) {
   let (ow, oh) = orig;
   if ow == 0 || oh == 0 {
      return (max_w.min(280), max_h.min(180));
   }
   let scale = (f64::from(max_w) / f64::from(ow))
      .min(f64::from(max_h) / f64::from(oh))
      .min(1.0);
   let w = (f64::from(ow) * scale).round().max(1.0) as u32;
   let h = (f64::from(w) * f64::from(oh) / f64::from(ow)).round().max(1.0) as u32;
   (w, h)
}

/// Returns true if `url` is a Discord CDN/proxy static image or video (excluding GIFs and stickers).
pub fn is_discord_media_url(url: &str) -> bool {
   let is_ext_proxy = url.starts_with("https://images-ext-1.discordapp.net/external/")
      || url.starts_with("https://images-ext-2.discordapp.net/external/");
   let is_discord_cdn = is_ext_proxy
      || url.starts_with("https://cdn.discordapp.com/")
      || url.starts_with("https://media.discordapp.net/");
   if !is_discord_cdn || url.contains("/stickers/") || is_gif_url(url) {
      return false;
   }
   if is_ext_proxy {
      return true;
   }
   let ext = url_path_ext(url);
   matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "avif" | "mp4" | "mov" | "webm")
}

/// Build an inline `Component::Image` preview `(preview_url, width, height, is_video)` ONLY
/// when exact aspect-ratio dimensions are known (or for Discord video proxy thumbnails).
pub fn media_preview_spec(
   url: &str,
   orig_dims: Option<(u32, u32)>,
   max_w: u32,
   max_h: u32,
) -> Option<(String, u32, u32, bool)> {
   if !is_discord_media_url(url) {
      return None;
   }
   let ext = url_path_ext(url);
   if matches!(ext.as_str(), "mp4" | "mov" | "webm") {
      let dims = orig_dims.filter(|&(w, h)| w > 0 && h > 0).unwrap_or((16, 9));
      let (vw, vh) = fit_media_dimensions(dims, max_w, max_h);
      let proxied = url.replacen("https://cdn.discordapp.com/", "https://media.discordapp.net/", 1);
      let sep = if proxied.contains('?') { '&' } else { '?' };
      let req_w = (vw * 2).min(960);
      let req_h = (vh * 2).min(540);
      return Some((format!("{proxied}{sep}format=webp&width={req_w}&height={req_h}"), vw, vh, true));
   }
   // Static images require verified dimensions so GPUI never clips or overlaps adjacent text.
   let dims = orig_dims.filter(|&(w, h)| w > 0 && h > 0)?;
   let (w, h) = fit_media_dimensions(dims, max_w, max_h);
   Some((url.to_owned(), w, h, false))
}

/// Strip bare `http(s)://...` URLs and orphan separators from display text when links
/// are already rendered as clickable buttons.
#[allow(dead_code)]
pub fn strip_bare_urls(input: &str) -> String {
   let mut kept = Vec::new();
   for word in input.split_whitespace() {
      let trimmed = word.trim_matches(|c: char| {
         matches!(c, '(' | ')' | '<' | '>' | '[' | ']' | '"' | '\'' | ',' | '.' | ';')
      });
      if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
         continue;
      }
      kept.push(word);
   }
   kept
      .join(" ")
      .trim()
      .trim_matches(|c: char| matches!(c, '|' | ':' | '·' | '—' | '–' | '-'))
      .trim()
      .to_owned()
}

/// Remove inline Markdown syntax (`***`, `**`, `__`, `*`, `_`, `` ` ``, `~~`, `||`,
/// backslash escapes, and `[label](url)`) for plain-text UI components.
pub fn strip_inline_markdown(input: &str) -> String {
   let mut s = String::with_capacity(input.len());
   let bytes = input.as_bytes();
   let mut i = 0;
   while i < bytes.len() {
      // Backslash escapes (\*, \_, \~, \`, \|, \>, \#, \\, \[, \])
      if bytes[i] == b'\\' && i + 1 < bytes.len() {
         let next = bytes[i + 1];
         if matches!(next, b'*' | b'_' | b'~' | b'`' | b'|' | b'>' | b'#' | b'\\' | b'[' | b']') {
            s.push(next as char);
            i += 2;
            continue;
         }
      }
      // [label](url) -> label (only match when no '[' or ']' appears inside label)
      if bytes[i] == b'[' {
         if let Some(rel_close) = input[i + 1..].find(']') {
            let label_end = i + 1 + rel_close;
            let label = &input[i + 1..label_end];
            if !label.contains('[')
               && !label.contains('\n')
               && bytes.get(label_end + 1) == Some(&b'(')
            {
               let url_start = label_end + 2;
               if let Some(close_par) = input[url_start..].find(')') {
                  let url = &input[url_start..url_start + close_par];
                  if !label.is_empty() && !url.is_empty() && !url.contains(' ') {
                     s.push_str(&strip_inline_markdown(label));
                     i = url_start + close_par + 1;
                     continue;
                  }
               }
            }
         }
      }
      // ***bold italic***
      if input[i..].starts_with("***") {
         if let Some(end) = input[i + 3..].find("***") {
            s.push_str(&strip_inline_markdown(&input[i + 3..i + 3 + end]));
            i = i + 3 + end + 3;
            continue;
         }
      }
      // **bold**, __underline__, ~~strike~~, ||spoiler||, ``code``
      if let Some(pair) = ["**", "__", "~~", "||", "``"]
         .into_iter()
         .find(|p| input[i..].starts_with(p))
      {
         if let Some(end) = input[i + 2..].find(pair) {
            let inner = &input[i + 2..i + 2 + end];
            if pair == "``" {
               s.push_str(inner);
            } else {
               s.push_str(&strip_inline_markdown(inner));
            }
            i = i + 2 + end + 2;
            continue;
         }
      }
      // `inline code`
      if bytes[i] == b'`' {
         if let Some(end) = input[i + 1..].find('`') {
            s.push_str(&input[i + 1..i + 1 + end]);
            i = i + 1 + end + 1;
            continue;
         }
      }
      // *italic* (only when not followed by whitespace)
      if bytes[i] == b'*' && i + 1 < bytes.len() && !bytes[i + 1].is_ascii_whitespace() {
         if let Some(end) = input[i + 1..].find('*') {
            let inner = &input[i + 1..i + 1 + end];
            if !inner.is_empty() && !inner.ends_with(char::is_whitespace) {
               s.push_str(&strip_inline_markdown(inner));
               i = i + 1 + end + 1;
               continue;
            }
         }
      }
      // _italic_ (respect word boundaries so snake_case is preserved)
      if bytes[i] == b'_' && i + 1 < bytes.len() && !bytes[i + 1].is_ascii_whitespace() {
         let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
         if prev_ok {
            if let Some(end) = input[i + 1..].find('_') {
               let close_idx = i + 1 + end;
               let next_ok = close_idx + 1 >= bytes.len() || !bytes[close_idx + 1].is_ascii_alphanumeric();
               let inner = &input[i + 1..close_idx];
               if next_ok && !inner.is_empty() && !inner.ends_with(char::is_whitespace) {
                  s.push_str(&strip_inline_markdown(inner));
                  i = close_idx + 1;
                  continue;
               }
            }
         }
      }
      let ch = input[i..].chars().next().unwrap();
      s.push(ch);
      i += ch.len_utf8();
   }
   s
}

/// Split a bullet line like `**Title:** rest` into `(Some("Title"), "rest")`.
#[allow(dead_code)]
pub fn split_bold_lead(line: &str) -> (Option<String>, String) {
   let trimmed = line.trim();
   if let Some(after_open) = trimmed.strip_prefix("**") {
      if let Some(end) = after_open.find("**") {
         let lead = after_open[..end].trim().trim_end_matches(':').trim();
         let rest = after_open[end + 2..].trim().trim_start_matches(':').trim();
         if !lead.is_empty() {
            return (Some(strip_inline_markdown(lead)), strip_inline_markdown(rest));
         }
      }
   }
   (None, strip_inline_markdown(trimmed))
}

/// Remove unsafe control characters while preserving tabs and newlines.
pub fn sanitize_report_text(input: &str) -> String {
   input
      .chars()
      .filter(|&c| !c.is_control() || matches!(c, '\n' | '\t'))
      .collect()
}

/// Returns true if a line looks like a Markdown table separator (`| --- | :---: |`).
pub fn is_table_separator_line(line: &str) -> bool {
   let trimmed = line.trim();
   if !trimmed.contains('|') || !trimmed.contains('-') {
      return false;
   }
   trimmed
      .chars()
      .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn parse_raw_table_cells(line: &str) -> Vec<String> {
   let trimmed = line.trim().trim_start_matches('|').trim_end_matches('|');
   trimmed.split('|').map(|c| c.trim().to_owned()).collect()
}

/// Parse Markdown table lines into `(headers, body_rows)` preserving raw inline Markdown.
pub fn parse_markdown_table(lines: &[&str]) -> (Vec<String>, Vec<Vec<String>>) {
   let mut all_rows: Vec<Vec<String>> = Vec::new();
   for &line in lines {
      if is_table_separator_line(line) {
         continue;
      }
      let cells = parse_raw_table_cells(line);
      if !cells.is_empty() {
         all_rows.push(cells);
      }
   }
   if all_rows.is_empty() {
      return (Vec::new(), Vec::new());
   }
   let headers = all_rows.remove(0);
   (headers, all_rows)
}

/// Format a compact Markdown table into an exact-width ASCII monospaced table ONLY when
/// every cell fits cleanly without truncation, wrapping, or embedded links/media.
/// Returns `None` for wide prose tables or tables containing links so callers can render
/// them losslessly as rich Discord Markup rows.
pub fn format_compact_ascii_table(headers: &[String], rows: &[Vec<String>]) -> Option<String> {
   if headers.is_empty() || headers.len() > 4 {
      return None;
   }
   let mut plain_rows: Vec<Vec<String>> = Vec::with_capacity(rows.len() + 1);
   let check_and_strip = |cells: &[String]| -> Option<Vec<String>> {
      let mut out = Vec::with_capacity(headers.len());
      for i in 0..headers.len() {
         let raw = cells.get(i).map(String::as_str).unwrap_or("");
         if raw.contains("http://") || raw.contains("https://") || raw.contains("[media:") {
            return None;
         }
         out.push(strip_inline_markdown(raw));
      }
      Some(out)
   };
   plain_rows.push(check_and_strip(headers)?);
   for r in rows {
      plain_rows.push(check_and_strip(r)?);
   }
   let col_count = headers.len();
   let mut widths = vec![1usize; col_count];
   for row in &plain_rows {
      for (i, cell) in row.iter().enumerate() {
         widths[i] = widths[i].max(cell.chars().count());
      }
   }
   let total_width: usize = widths.iter().sum::<usize>() + 3 * col_count + 1;
   if total_width > 72 {
      return None;
   }

   let sep_line = || -> String {
      let mut s = String::from("+");
      for &w in &widths {
         for _ in 0..(w + 2) {
            s.push('-');
         }
         s.push('+');
      }
      s
   };

   let mut out = String::new();
   out.push_str(&sep_line());
   out.push('\n');
   for (r_idx, row) in plain_rows.iter().enumerate() {
      out.push('|');
      for (c_idx, &w) in widths.iter().enumerate() {
         let cell = row.get(c_idx).map(String::as_str).unwrap_or("");
         let pad = w.saturating_sub(cell.chars().count());
         out.push(' ');
         out.push_str(cell);
         for _ in 0..=pad {
            out.push(' ');
         }
         out.push('|');
      }
      out.push('\n');
      if r_idx == 0 && plain_rows.len() > 1 {
         out.push_str(&sep_line());
         out.push('\n');
      }
   }
   out.push_str(&sep_line());
   Some(out)
}

/// Split a Markdown report into top-level `(title, markdown_body)` sections by `#` / `##` headings,
/// ignoring heading markers inside fenced code blocks.
pub fn split_report_sections(body: &str) -> Vec<(String, String)> {
   let mut sections: Vec<(String, String)> = Vec::new();
   let mut cur_title = String::new();
   let mut cur_lines: Vec<&str> = Vec::new();
   let mut in_code = false;

   for line in body.lines() {
      let trimmed = line.trim();
      if trimmed.starts_with("```") {
         in_code = !in_code;
         cur_lines.push(line);
         continue;
      }
      if !in_code {
         if let Some(heading) = trimmed
            .strip_prefix("## ")
            .or_else(|| trimmed.strip_prefix("# "))
         {
            if !cur_title.is_empty() || cur_lines.iter().any(|l| !l.trim().is_empty()) {
               sections.push((cur_title, cur_lines.join("\n")));
            }
            cur_title = strip_inline_markdown(heading.trim());
            cur_lines = Vec::new();
            continue;
         }
      }
      cur_lines.push(line);
   }
   if !cur_title.is_empty() || cur_lines.iter().any(|l| !l.trim().is_empty()) {
      sections.push((cur_title, cur_lines.join("\n")));
   }
   sections
}

/// A write action proposed by the embedded AI assistant, requiring explicit user confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProposedAction {
   pub action:     String,
   pub channel_id: String,
   pub message_id: String,
   pub content:    String,
   pub emoji:      String,
   pub reply_to:   String,
   pub summary:    String,
}

fn is_valid_snowflake(s: &str) -> bool {
   (15..=22).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// Extract optional `discord-draft` and `discord-action` fenced blocks from an assistant reply,
/// returning `(display_markdown, optional_draft, proposed_actions)`.
pub fn parse_assistant_directives(raw: &str) -> (String, Option<String>, Vec<ProposedAction>) {
   let lines: Vec<&str> = raw.lines().collect();
   let mut display_lines: Vec<&str> = Vec::with_capacity(lines.len());
   let mut draft: Option<String> = None;
   let mut actions: Vec<ProposedAction> = Vec::new();
   let mut i = 0usize;

   while i < lines.len() {
      let trimmed = lines[i].trim();
      if trimmed.eq_ignore_ascii_case("```discord-draft") {
         i += 1;
         let mut buf = Vec::new();
         while i < lines.len() && !lines[i].trim().starts_with("```") {
            buf.push(lines[i]);
            i += 1;
         }
         if i < lines.len() {
            i += 1;
         }
         let text = buf.join("\n").trim().to_owned();
         if !text.is_empty() {
            draft = Some(text);
         }
         continue;
      }
      if trimmed.eq_ignore_ascii_case("```discord-action") {
         i += 1;
         let mut buf = Vec::new();
         while i < lines.len() && !lines[i].trim().starts_with("```") {
            buf.push(lines[i]);
            i += 1;
         }
         if i < lines.len() {
            i += 1;
         }
         let json_str = buf.join("\n");
         if let Ok(v) = serde_json::from_str::<serde_json::Value>(&json_str) {
            let act = v.get("action").and_then(|x| x.as_str()).unwrap_or("").trim();
            let cid = v.get("channel_id").and_then(|x| x.as_str()).unwrap_or("").trim();
            let mid = v.get("message_id").and_then(|x| x.as_str()).unwrap_or("").trim();
            let content = v.get("content").and_then(|x| x.as_str()).unwrap_or("").trim();
            let emoji = v.get("emoji").and_then(|x| x.as_str()).unwrap_or("").trim();
            let reply_to = v.get("reply_to").and_then(|x| x.as_str()).unwrap_or("").trim();
            let summary = v.get("summary").and_then(|x| x.as_str()).unwrap_or("").trim();
            let valid = match act {
               "send_message" => is_valid_snowflake(cid) && !content.is_empty(),
               "react" => is_valid_snowflake(cid) && is_valid_snowflake(mid) && !emoji.is_empty(),
               "edit_message" => is_valid_snowflake(cid) && is_valid_snowflake(mid) && !content.is_empty(),
               "delete_message" | "pin_message" => is_valid_snowflake(cid) && is_valid_snowflake(mid),
               _ => false,
            };
            if valid {
               actions.push(ProposedAction {
                  action:     act.to_owned(),
                  channel_id: cid.to_owned(),
                  message_id: mid.to_owned(),
                  content:    content.to_owned(),
                  emoji:      emoji.to_owned(),
                  reply_to:   if is_valid_snowflake(reply_to) { reply_to.to_owned() } else { String::new() },
                  summary:    if summary.is_empty() { format!("{act} ({cid})") } else { summary.to_owned() },
               });
            }
         }
         continue;
      }
      display_lines.push(lines[i]);
      i += 1;
   }

   let display = display_lines.join("\n").trim().to_owned();
   (display, draft, actions)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn truncate_utf8_respects_multibyte_boundaries() {
      let s = "Hello 🎄 world";
      assert_eq!(truncate_utf8(s, 8), "Hello ");
      assert_eq!(truncate_utf8(s, 10), "Hello 🎄");
      assert_eq!(truncate_utf8(s, 100), s);
   }

   #[test]
   fn url_encode_encodes_spaces_and_symbols() {
      assert_eq!(url_encode("hello world/a?b=1"), "hello%20world%2Fa%3Fb%3D1");
   }

   #[test]
   fn base64_encodes_standard_vectors() {
      assert_eq!(encode_base64(b""), "");
      assert_eq!(encode_base64(b"f"), "Zg==");
      assert_eq!(encode_base64(b"fo"), "Zm8=");
      assert_eq!(encode_base64(b"foo"), "Zm9v");
      assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
   }

   #[test]
   fn loopback_url_check_blocks_remote_hosts() {
      assert!(is_loopback_url("http://127.0.0.1:7842"));
      assert!(is_loopback_url("http://localhost:7842"));
      assert!(is_loopback_url("http://127.0.0.1"));
      assert!(is_loopback_url("http://localhost"));
      assert!(!is_loopback_url("https://example.com"));
      assert!(!is_loopback_url("http://192.168.1.10:7842"));
      assert!(!is_loopback_url("http://localhost:7842@evil.com"));
      assert!(!is_loopback_url("http://127.0.0.1:abc"));
   }

   #[test]
   fn channel_blocklist_matches_csv_and_whitespace() {
      assert!(is_channel_blocked("123456789012345678", "123456789012345678"));
      assert!(is_channel_blocked("222", "111, 222 , 333"));
      assert!(is_channel_blocked("333", "111 222\n333"));
      assert!(!is_channel_blocked("22", "111, 222, 333"));
      assert!(!is_channel_blocked("", "111, 222"));
   }

   #[test]
   fn strips_inline_markdown_and_splits_bold_lead() {
      assert_eq!(
         strip_inline_markdown("***Hi*** _italic_ **bold** __under__ ~~old~~ `code` ||hid|| \\*lit\\* [Docs](https://example.com)"),
         "Hi italic bold under old code hid *lit* Docs"
      );
      assert_eq!(strip_inline_markdown("keep_snake_case intact"), "keep_snake_case intact");
      let (lead, rest) = split_bold_lead("**2026-12-16 — Oferta:** Precio **$760**");
      assert_eq!(lead.as_deref(), Some("2026-12-16 — Oferta"));
      assert_eq!(rest, "Precio $760");
   }

   #[test]
   fn resolves_all_discord_entities_and_timestamps() {
      let users = vec![("276051546553188352".into(), "alice".into())];
      let channels = vec![("1335541066656649258".into(), "announcements".into())];
      let roles = vec![("999888777666555444".into(), "Admins".into())];
      let text = "DM <@276051546553188352> in <#1335541066656649258> <@&999888777666555444> </poll create:12345> <id:guide> at <t:1771185600:F> (<t:1771185600:R>) <:fire:12345> <https://example.com> ||secret||";
      let resolved = resolve_discord_syntax(text, &users, &channels, &roles, 0, 1771185600 + 7200);
      assert!(resolved.contains("@alice"));
      assert!(resolved.contains("#announcements"));
      assert!(resolved.contains("@Admins"));
      assert!(resolved.contains("/poll create"));
      assert!(resolved.contains("#Server Guide"));
      assert!(resolved.contains("Sun, 15 Feb 2026 20:00"));
      assert!(resolved.contains("2h ago"));
      assert!(resolved.contains(":fire:"));
      assert!(resolved.contains("https://example.com"));
      assert!(!resolved.contains("<https://"));
      assert!(resolved.contains("secret"));
      assert!(!resolved.contains("<@"));
      assert!(!resolved.contains("<t:"));

      let links = extract_links("See [Falcon Docs](https://docs.corvus-labs.io/falcon#quic) and https://github.com/corvus-labs-io/");
      assert_eq!(links.len(), 2);
      assert_eq!(links[0], ("Falcon Docs".into(), "https://docs.corvus-labs.io/falcon#quic".into()));
      assert_eq!(links[1], ("github.com/corvus-labs-io".into(), "https://github.com/corvus-labs-io/".into()));

      assert_eq!(
         friendly_link_label("https://cdn.discordapp.com/attachments/1/2/Giveaway_Short.mp4?ex=1&is=2"),
         "▶ Giveaway_Short.mp4"
      );
      assert_eq!(
         friendly_link_label("https://cdn.discordapp.com/attachments/1/2/Screenshot.png?ex=1"),
         "Screenshot.png"
      );
      let (thumb, w, h, is_vid) = media_preview_spec(
         "https://cdn.discordapp.com/attachments/1/2/Giveaway_Short.mp4?ex=1",
         Some((1280, 720)),
         440,
         260,
      )
      .unwrap();
      assert!(thumb.starts_with("https://media.discordapp.net/attachments/1/2/Giveaway_Short.mp4?ex=1&format=webp"));
      assert!(is_vid);
      assert_eq!((w, h), (440, 248));
      // Portrait images preserve exact aspect ratio (never 280x240 overflow!)
      assert_eq!(fit_media_dimensions((182, 261), 440, 260), (181, 260));
      assert_eq!(fit_media_dimensions((1113, 435), 440, 260), (440, 172));
      assert_eq!(fit_media_dimensions((675, 156), 440, 260), (440, 102));
      // Static images with unknown dimensions must not guess an overflowing box
      assert!(media_preview_spec("https://cdn.discordapp.com/attachments/1/2/a.png", None, 440, 260).is_none());
      // Brackets before a Markdown link must NOT corrupt the extracted label
      let bracketed = extract_links("- **[2026-09-24] Estereg:** Publicó [image.png](https://cdn.discordapp.com/attachments/1/2/image.png)");
      assert_eq!(bracketed.len(), 1);
      assert_eq!(bracketed[0].0, "image.png");
      assert_eq!(
         strip_inline_markdown("**[2026-09-24] Estereg:** [image.png](https://example.com/a.png)"),
         "[2026-09-24] Estereg: image.png"
      );
      // Canonical media key matches despite query params and cdn vs media host
      assert_eq!(
         canonical_media_key("https://cdn.discordapp.com/attachments/1/2/a.png?ex=1&hm=2&"),
         canonical_media_key("https://media.discordapp.net/attachments/1/2/a.png?ex=9")
      );
      // Media tokens extract cleanly and strip orphan attachment labels
      let (clean_line, ids) = extract_media_tokens("  - Adjuntos: [media:1 image.png] [media:2]");
      assert!(clean_line.is_empty());
      assert_eq!(ids, vec![1, 2]);
      let (clean_prose, ids2) = extract_media_tokens("- Estereg subió captura [media:3]");
      assert_eq!(clean_prose, "- Estereg subió captura");
      assert_eq!(ids2, vec![3]);
      // GIF URLs are stripped from channel message text
      assert!(strip_gif_urls("https://tenor.com/view/funny-gif-123").is_empty());
      assert!(strip_gif_urls("https://klipy.com/gifs/haram-heisenberg-2").is_empty());
      assert_eq!(strip_gif_urls("Hola https://tenor.com/abc.gif mundo"), "Hola mundo");
      assert_eq!(
         strip_bare_urls("Video del sorteo (2026-02-16): https://cdn.discordapp.com/attachments/1/2/a.mp4?ex=1"),
         "Video del sorteo (2026-02-16)"
      );
      // Duplicate URLs (with/without trailing slash or inside Markdown link) must deduplicate
      let dedup = extract_links("https://axiom.trade/ | [axiom.trade](https://axiom.trade)");
      assert_eq!(dedup.len(), 1);
      // GIFs and stickers are ignored for previews
      assert!(media_preview_spec("https://media.tenor.com/abc/8fY4ql0rcw.gif", Some((200, 200)), 440, 260).is_none());
      assert!(media_preview_spec("https://cdn.discordapp.com/attachments/1/2/anim.gif", Some((200, 200)), 440, 260).is_none());
      assert!(media_preview_spec("https://media.discordapp.net/stickers/123.png", Some((200, 200)), 440, 260).is_none());
      // Orphan separators cleaned up
      assert_eq!(strip_bare_urls("| vista previa |"), "vista previa");

      // Assistant draft and action directive parsing
      let reply = "Aquí tienes el borrador:\n```discord-draft\nHola equipo!\n```\n```discord-action\n{\"action\":\"send_message\",\"channel_id\":\"123456789012345678\",\"content\":\"Hola equipo!\",\"summary\":\"Enviar saludo\"}\n```";
      let (disp, draft, acts) = parse_assistant_directives(reply);
      assert_eq!(disp, "Aquí tienes el borrador:");
      assert_eq!(draft.as_deref(), Some("Hola equipo!"));
      assert_eq!(acts.len(), 1);
      assert_eq!(acts[0].action, "send_message");
      assert_eq!(acts[0].summary, "Enviar saludo");
   }
}
