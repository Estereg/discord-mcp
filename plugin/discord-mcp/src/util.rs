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
}
