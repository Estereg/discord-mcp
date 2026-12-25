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

/// Convert a Unix timestamp (seconds) to a local human-readable string using
/// Howard Hinnant's civil calendar algorithm (no external crates required).
pub fn format_unix_timestamp(ts: i64, style: Option<char>, local_offset_secs: i64) -> String {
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

   match style {
      Some('t') => format!("{hour:02}:{minute:02}"),
      Some('T') => format!("{hour:02}:{minute:02}:{second:02}"),
      Some('d') | Some('D') => format!("{year:04}-{month:02}-{day:02}"),
      _ => format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}"),
   }
}

/// Resolve Discord-specific markup (`<@id>`, `<@!id>`, `<#id>`, `<@&id>`, `<t:ts:style>`,
/// `<:emoji:id>`, `<a:emoji:id>`, `||spoiler||`) into human-readable text.
pub fn resolve_discord_syntax(
   input: &str,
   users: &[(String, String)],
   channels: &[(String, String)],
   roles: &[(String, String)],
   local_offset_secs: i64,
) -> String {
   let mut out = String::with_capacity(input.len());
   let bytes = input.as_bytes();
   let mut i = 0;

   while i < bytes.len() {
      // ||spoiler||
      if i + 1 < bytes.len() && bytes[i] == b'|' && bytes[i + 1] == b'|' {
         if let Some(end) = input[i + 2..].find("||") {
            out.push_str(&input[i + 2..i + 2 + end]);
            i = i + 2 + end + 2;
            continue;
         }
      }

      if bytes[i] == b'<' {
         if let Some(close_rel) = input[i + 1..].find('>') {
            let token = &input[i + 1..i + 1 + close_rel];
            // <t:1771185600:f> or <t:1771185600>
            if let Some(rest) = token.strip_prefix("t:") {
               let (ts_str, style) = match rest.split_once(':') {
                  Some((a, b)) => (a, b.chars().next()),
                  None => (rest, None),
               };
               if let Ok(ts) = ts_str.parse::<i64>() {
                  out.push_str(&format_unix_timestamp(ts, style, local_offset_secs));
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

/// Extract `http://` and `https://` URLs from a line of text.
pub fn extract_urls(input: &str) -> Vec<String> {
   let mut out = Vec::new();
   for word in input.split_whitespace() {
      let candidate = word.trim_matches(|c: char| matches!(c, '(' | ')' | '<' | '>' | '[' | ']' | '"' | '\'' | ',' | '.' | ';'));
      if candidate.starts_with("https://") || candidate.starts_with("http://") {
         if !out.iter().any(|u| u == candidate) {
            out.push(candidate.to_owned());
         }
      }
   }
   out
}

/// Collect numeric Discord user/channel IDs referenced as `<@id>`, `<@!id>`, or `<#id>`.
pub fn collect_mention_ids(input: &str) -> (Vec<String>, Vec<String>) {
   let mut user_ids = Vec::new();
   let mut channel_ids = Vec::new();
   let mut rest = input;
   while let Some(open) = rest.find('<') {
      rest = &rest[open + 1..];
      let Some(close) = rest.find('>') else { break };
      let token = &rest[..close];
      if let Some(id) = token.strip_prefix("@!").or_else(|| token.strip_prefix('@')) {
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
   (user_ids, channel_ids)
}

/// Remove inline Markdown syntax (`**bold**`, `*italic*`, `` `code` ``, `~~strike~~`,
/// `||spoiler||`, `[label](url)`) for plain-text UI components that do not parse Markdown.
pub fn strip_inline_markdown(input: &str) -> String {
   let mut s = String::with_capacity(input.len());
   let bytes = input.as_bytes();
   let mut i = 0;
   while i < bytes.len() {
      // [label](url) -> label (url)
      if bytes[i] == b'[' {
         if let Some(close_br) = input[i + 1..].find("](") {
            let label_end = i + 1 + close_br;
            let url_start = label_end + 2;
            if let Some(close_par) = input[url_start..].find(')') {
               let label = &input[i + 1..label_end];
               let url = &input[url_start..url_start + close_par];
               if !label.is_empty() && !url.is_empty() && !url.contains(' ') {
                  s.push_str(&strip_inline_markdown(label));
                  if label != url {
                     s.push_str(" (");
                     s.push_str(url);
                     s.push(')');
                  }
                  i = url_start + close_par + 1;
                  continue;
               }
            }
         }
      }
      // **bold** or __bold__ or ~~strike~~
      if i + 1 < bytes.len()
         && ((bytes[i] == b'*' && bytes[i + 1] == b'*')
            || (bytes[i] == b'_' && bytes[i + 1] == b'_')
            || (bytes[i] == b'~' && bytes[i + 1] == b'~'))
      {
         let delim = &input[i..i + 2];
         if let Some(end) = input[i + 2..].find(delim) {
            s.push_str(&strip_inline_markdown(&input[i + 2..i + 2 + end]));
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
      let ch = input[i..].chars().next().unwrap();
      s.push(ch);
      i += ch.len_utf8();
   }
   s
}

/// Split a bullet line like `**Title:** rest` into `(Some("Title"), "rest")`.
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
         strip_inline_markdown("**2026-12-16:** *raw UDP* with `geyserbench` and [docs](https://example.com)"),
         "2026-12-16: raw UDP with geyserbench and docs (https://example.com)"
      );
      assert_eq!(strip_inline_markdown("keep_snake_case intact"), "keep_snake_case intact");
      let (lead, rest) = split_bold_lead("**2026-12-16 — Oferta:** Precio **$760**");
      assert_eq!(lead.as_deref(), Some("2026-12-16 — Oferta"));
      assert_eq!(rest, "Precio $760");
   }

   #[test]
   fn resolves_discord_mentions_timestamps_emojis_and_urls() {
      let users = vec![("276051546553188352".into(), "alice".into())];
      let channels = vec![("1335541066656649258".into(), "announcements".into())];
      let roles = vec![("999888777666555444".into(), "Admins".into())];
      let text = "DM <@276051546553188352> in <#1335541066656649258> <@&999888777666555444> at <t:1771185600:f> <:fire:12345> ||secret||";
      let resolved = resolve_discord_syntax(text, &users, &channels, &roles, 0);
      assert!(resolved.contains("@alice"));
      assert!(resolved.contains("#announcements"));
      assert!(resolved.contains("@Admins"));
      assert!(resolved.contains("2026-02-15 20:00"));
      assert!(resolved.contains(":fire:"));
      assert!(resolved.contains("secret"));
      assert!(!resolved.contains("<@"));
      assert!(!resolved.contains("<t:"));

      let urls = extract_urls("See (https://docs.corvus-labs.io/falcon#quic).");
      assert_eq!(urls, vec!["https://docs.corvus-labs.io/falcon#quic"]);
   }
}
