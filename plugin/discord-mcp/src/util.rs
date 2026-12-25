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

/// Extract clickable `(label, url)` pairs from both `[label](https://...)` Markdown links
/// and bare `http(s)://...` URLs without duplicates.
pub fn extract_links(input: &str) -> Vec<(String, String)> {
   let mut out: Vec<(String, String)> = Vec::new();
   let mut seen_keys: Vec<String> = Vec::new();
   let mut remainder = String::with_capacity(input.len());
   let bytes = input.as_bytes();
   let mut i = 0;

   // First pass: Markdown links [label](url), removing them from `remainder`
   while i < bytes.len() {
      if bytes[i] == b'[' {
         if let Some(close_br) = input[i + 1..].find("](") {
            let label_end = i + 1 + close_br;
            let url_start = label_end + 2;
            if let Some(close_par) = input[url_start..].find(')') {
               let label = strip_inline_markdown(&input[i + 1..label_end]);
               let url = input[url_start..url_start + close_par].trim();
               if (url.starts_with("https://") || url.starts_with("http://"))
                  && !url.contains(char::is_whitespace)
               {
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

fn url_path_ext(url: &str) -> String {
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
         if clean.len() <= 40 {
            return clean;
         }
      }
      return "Imagen externa".to_owned();
   }

   if is_media || without_query.contains("cdn.discordapp.com/") || without_query.contains("media.discordapp.net/") {
      if let Some(fname) = without_query.rsplit('/').next().filter(|s| !s.is_empty()) {
         let clean = fname.replace("%20", " ");
         return if is_video {
            format!("▶ {clean}")
         } else {
            clean
         };
      }
   }
   let stripped = url
      .strip_prefix("https://")
      .or_else(|| url.strip_prefix("http://"))
      .unwrap_or(url)
      .trim_end_matches('/');
   if stripped.len() > 72 {
      format!("{}...", truncate_utf8(stripped, 69))
   } else {
      stripped.to_owned()
   }
}

/// Fit original `(orig_w, orig_h)` proportionally into `(max_w, max_h)` without distortion or overflow.
pub fn fit_media_dimensions(orig: Option<(u32, u32)>, max_w: u32, max_h: u32) -> (u32, u32) {
   let Some((ow, oh)) = orig.filter(|&(w, h)| w > 0 && h > 0) else {
      return (max_w.min(280), max_h.min(240));
   };
   let scale = (max_w as f32 / ow as f32)
      .min(max_h as f32 / oh as f32)
      .min(1.0);
   let w = ((ow as f32) * scale).round().max(48.0) as u32;
   let h = ((oh as f32) * scale).round().max(48.0) as u32;
   (w, h)
}

/// Return an inline `Component::Image` preview `(url, width, height)` ONLY for
/// Discord CDN/proxy static images and video thumbnails (ignoring GIFs and stickers).
pub fn media_preview_url(url: &str, orig_dims: Option<(u32, u32)>) -> Option<(String, u32, u32)> {
   let is_ext_proxy = url.starts_with("https://images-ext-1.discordapp.net/external/")
      || url.starts_with("https://images-ext-2.discordapp.net/external/");
   let is_discord_cdn = is_ext_proxy
      || url.starts_with("https://cdn.discordapp.com/")
      || url.starts_with("https://media.discordapp.net/");
   if !is_discord_cdn || url.contains("/stickers/") {
      return None;
   }
   let ext = url_path_ext(url);
   if ext == "gif" || url.to_ascii_lowercase().contains(".gif") {
      return None;
   }
   let (w, h) = fit_media_dimensions(orig_dims, 380, 260);
   if is_ext_proxy {
      return Some((url.to_owned(), w, h));
   }
   if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "avif") {
      return Some((url.to_owned(), w, h));
   }
   // Discord media proxy serves static WebP thumbnails for video attachments
   if matches!(ext.as_str(), "mp4" | "mov" | "webm") {
      let proxied = url.replacen("https://cdn.discordapp.com/", "https://media.discordapp.net/", 1);
      let sep = if proxied.contains('?') { '&' } else { '?' };
      let (vw, vh) = fit_media_dimensions(orig_dims.or(Some((16, 9))), 380, 220);
      return Some((format!("{proxied}{sep}format=webp&width=640&height=360"), vw, vh));
   }
   None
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
      // [label](url) -> label (URL is rendered as a clickable button)
      if bytes[i] == b'[' {
         if let Some(close_br) = input[i + 1..].find("](") {
            let label_end = i + 1 + close_br;
            let url_start = label_end + 2;
            if let Some(close_par) = input[url_start..].find(')') {
               let label = &input[i + 1..label_end];
               let url = &input[url_start..url_start + close_par];
               if !label.is_empty() && !url.is_empty() && !url.contains(' ') {
                  s.push_str(&strip_inline_markdown(label));
                  i = url_start + close_par + 1;
                  continue;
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

fn parse_table_cells(line: &str) -> Vec<String> {
   let trimmed = line.trim().trim_start_matches('|').trim_end_matches('|');
   trimmed
      .split('|')
      .map(|c| strip_inline_markdown(c.trim()))
      .collect()
}

/// Format Markdown table lines into an aligned ASCII monospaced table bounded to 74 chars
/// so it never soft-wraps or misaligns inside a modal code block.
pub fn format_markdown_table(lines: &[&str]) -> String {
   let mut rows: Vec<Vec<String>> = Vec::new();
   for &line in lines {
      if is_table_separator_line(line) {
         continue;
      }
      let cells = parse_table_cells(line);
      if !cells.is_empty() {
         rows.push(cells);
      }
   }
   if rows.is_empty() {
      return String::new();
   }
   let col_count = rows.iter().map(Vec::len).max().unwrap_or(0);
   if col_count == 0 {
      return String::new();
   }
   let mut widths = vec![3usize; col_count];
   for row in &rows {
      for (i, cell) in row.iter().enumerate() {
         widths[i] = widths[i].max(cell.chars().count());
      }
   }
   // Total width = sum(widths) + 3 * col_count + 1; keep <= 74 so it never wraps.
   let overhead = 3 * col_count + 1;
   let max_content = 74usize.saturating_sub(overhead).max(col_count * 4);
   while widths.iter().sum::<usize>() > max_content {
      if let Some((idx, _)) = widths.iter().enumerate().max_by_key(|&(_, w)| w) {
         if widths[idx] <= 4 {
            break;
         }
         widths[idx] -= 1;
      } else {
         break;
      }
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
   for (r_idx, row) in rows.iter().enumerate() {
      out.push('|');
      for (c_idx, &w) in widths.iter().enumerate() {
         let raw = row.get(c_idx).map(String::as_str).unwrap_or("");
         let char_len = raw.chars().count();
         let cell = if char_len > w {
            let clipped: String = raw.chars().take(w.saturating_sub(1)).collect();
            format!("{clipped}~")
         } else {
            raw.to_owned()
         };
         let pad = w.saturating_sub(cell.chars().count());
         out.push(' ');
         out.push_str(&cell);
         for _ in 0..=pad {
            out.push(' ');
         }
         out.push('|');
      }
      out.push('\n');
      if r_idx == 0 && rows.len() > 1 {
         out.push_str(&sep_line());
         out.push('\n');
      }
   }
   out.push_str(&sep_line());
   out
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
      let (thumb, w, h) = media_preview_url("https://cdn.discordapp.com/attachments/1/2/Giveaway_Short.mp4?ex=1").unwrap();
      assert!(thumb.starts_with("https://media.discordapp.net/attachments/1/2/Giveaway_Short.mp4?ex=1&format=webp"));
      assert_eq!((w, h), (360, 200));
      assert_eq!(
         strip_bare_urls("Video del sorteo (2026-02-16): https://cdn.discordapp.com/attachments/1/2/a.mp4?ex=1"),
         "Video del sorteo (2026-02-16)"
      );
      // Duplicate URLs (with/without trailing slash or inside Markdown link) must deduplicate
      let dedup = extract_links("https://axiom.trade/ | [axiom.trade](https://axiom.trade)");
      assert_eq!(dedup.len(), 1);
      // GIFs and stickers are ignored for previews
      assert!(media_preview_url("https://media.tenor.com/abc/8fY4ql0rcw.gif").is_none());
      assert!(media_preview_url("https://cdn.discordapp.com/attachments/1/2/anim.gif").is_none());
      assert!(media_preview_url("https://media.discordapp.net/stickers/123.png").is_none());
      // Orphan separators cleaned up
      assert_eq!(strip_bare_urls("| vista previa |"), "vista previa");
   }
}
