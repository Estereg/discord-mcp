use crate::sunbird::plugin::{
   appearance, discord, discord_write, sounds, tweaks,
   ui::{add_voice_status, record_voice_message},
};
use crate::*;

pub(super) async fn dispatch(
   method: &str,
   path: &str,
   item: &serde_json::Value,
) -> Option<serde_json::Value> {
   let res = match method {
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
         if !is_safe_theme_filename(file) {
            return Some(serde_json::json!({ "ok": false, "error": "Invalid theme filename" }));
         }
         match appearance::apply_theme(file) {
            Ok(look) => {
               HELD.with(|h| {
                  if let Some(ref mut held) = *h.borrow_mut() {
                     held.themes.push(look);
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
                     held.themes.push(look);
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
               held.themes.clear();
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
                     held.fonts = Some(look);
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
                  Some(n) => {
                     let hide_key = format!("hide:{n}");
                     held.tweaks.retain(|(k, _)| k != n && k != &hide_key);
                  },
                  None => held.tweaks.clear(),
               }
            }
         });
         serde_json::json!({ "ok": true })
      },
      "VOICE_ACTION" => {
         let action_name = item
            .get("body")
            .and_then(|b| b.as_str().or_else(|| b.get("action").and_then(|v| v.as_str())))
            .unwrap_or("");
         let action = match action_name {
            "toggle_mute" => discord_write::VoiceAction::ToggleMute,
            "toggle_deafen" => discord_write::VoiceAction::ToggleDeafen,
            "leave" => discord_write::VoiceAction::Leave,
            _ => return Some(serde_json::json!({ "ok": false, "error": "action must be toggle_mute, toggle_deafen, or leave" })),
         };
         match discord_write::voice(action).await {
            Ok(()) => serde_json::json!({ "ok": true, "action": action_name }),
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
         }
      },
      // Checks the account here too: it can change between the bridge's own
      // check and this call.
      #[cfg(feature = "dm-calls")]
      "START_CALL" => {
         let id = |key: &str| {
            let body = item.get("body")?;
            body.get(key)?.as_str()?.parse::<u64>().ok()
         };
         let (Some(channel), Some(account)) = (id("channel_id"), id("account_id")) else {
            return Some(serde_json::json!({ "ok": false, "error": "channel_id and account_id are required" }));
         };
         if host::current_user() != Some(account) {
            return Some(serde_json::json!({ "ok": false, "error": "another account is in front" }));
         }
         match discord_write::start_call(channel).await {
            Ok(()) => serde_json::json!({ "ok": true }),
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
         }
      },
      "SHARE_SOURCES" => match discord::share_sources().await {
         Ok(sources) => {
            let map_list = |list: Vec<discord::ShareSource>| -> Vec<serde_json::Value> {
               list.into_iter().map(|s| serde_json::json!({ "id": s.id, "name": s.name })).collect()
            };
            serde_json::json!({
               "ok": true,
               "screens": map_list(sources.screens),
               "cameras": map_list(sources.cameras),
               "front_window": sources.front_window.map(|w| serde_json::json!({ "id": w.id, "name": w.name })),
               "cursor_screen": discord::cursor_screen(),
            })
         },
         Err(e) => serde_json::json!({ "ok": false, "error": e }),
      },
      "LAST_SHARE" => match discord::last_share() {
         Some(share) => serde_json::json!({ "ok": true, "share": { "source": share.source, "sound": share.sound } }),
         None => serde_json::json!({ "ok": true, "share": serde_json::Value::Null }),
      },
      "SHARE_SCREEN" => {
         let source = item.get("body").and_then(|b| b.get("source")).and_then(|v| v.as_str()).unwrap_or("");
         let sound = item.get("body").and_then(|b| b.get("sound")).and_then(|v| v.as_bool());
         if source.is_empty() {
            return Some(serde_json::json!({ "ok": false, "error": "source is required" }));
         }
         match discord_write::share_screen(source.to_string(), sound).await {
            Ok(()) => serde_json::json!({ "ok": true, "source": source }),
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
         }
      },
      "STOP_STREAM" => {
         let key = item
            .get("body")
            .and_then(|b| b.as_str().or_else(|| b.get("key").and_then(|v| v.as_str())))
            .unwrap_or("");
         if key.is_empty() {
            return Some(serde_json::json!({ "ok": false, "error": "stream key is required" }));
         }
         match discord_write::stop_stream(key.to_string()).await {
            Ok(()) => serde_json::json!({ "ok": true, "key": key }),
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
         }
      },
      "RECORD_VOICE_MESSAGE" => {
         let cid_str = item
            .get("body")
            .and_then(|b| b.as_str().or_else(|| b.get("channel_id").and_then(|v| v.as_str())))
            .unwrap_or("");
         match cid_str.parse::<u64>() {
            Ok(cid) => match record_voice_message(cid) {
               Ok(()) => serde_json::json!({ "ok": true, "channel_id": cid_str }),
               Err(e) => serde_json::json!({ "ok": false, "error": e.name() }),
            },
            Err(_) => serde_json::json!({ "ok": false, "error": "Invalid channel_id snowflake" }),
         }
      },
      "SOUNDS_LIST" => match sounds::names() {
         Ok(names) => serde_json::json!({ "ok": true, "sounds": names }),
         Err(e) => serde_json::json!({ "ok": false, "error": e.name() }),
      },
      "SOUND_SILENCE" => {
         let name = item
            .get("body")
            .and_then(|b| b.as_str().or_else(|| b.get("name").and_then(|v| v.as_str())))
            .unwrap_or("");
         if name.is_empty() {
            return Some(serde_json::json!({ "ok": false, "error": "sound name is required" }));
         }
         match sounds::silence(name) {
            Ok(held_sound) => {
               HELD.with(|h| {
                  if let Some(ref mut held) = *h.borrow_mut() {
                     held.silenced_sounds.retain(|(k, _)| k != name);
                     held.silenced_sounds.push((name.to_owned(), held_sound));
                  }
               });
               serde_json::json!({ "ok": true, "name": name })
            },
            Err(e) => serde_json::json!({ "ok": false, "error": e.name() }),
         }
      },
      "SOUND_CLEAR" => {
         let name = item
            .get("body")
            .and_then(|b| b.as_str().or_else(|| b.get("name").and_then(|v| v.as_str())));
         HELD.with(|h| {
            if let Some(ref mut held) = *h.borrow_mut() {
               match name {
                  Some(n) if !n.is_empty() => held.silenced_sounds.retain(|(k, _)| k != n),
                  _ => held.silenced_sounds.clear(),
               }
            }
         });
         serde_json::json!({ "ok": true })
      },
      "TWEAK_HIDE" => {
         let id = item
            .get("body")
            .and_then(|b| b.as_str().or_else(|| b.get("id").and_then(|v| v.as_str())))
            .unwrap_or("");
         if id.is_empty() {
            return Some(serde_json::json!({ "ok": false, "error": "id is required" }));
         }
         match tweaks::hide(id) {
            Ok(held_item) => {
               HELD.with(|h| {
                  if let Some(ref mut held) = *h.borrow_mut() {
                     held.tweaks.push((format!("hide:{id}"), held_item));
                  }
               });
               serde_json::json!({ "ok": true, "id": id })
            },
            Err(e) => serde_json::json!({ "ok": false, "error": e.name() }),
         }
      },
      "OPEN_THEMES_FOLDER" => match appearance::open_themes_folder() {
         Ok(()) => serde_json::json!({ "ok": true }),
         Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
      },
      "SET_VOICE_STATUS" => {
         let text = item
            .get("body")
            .and_then(|b| b.as_str().or_else(|| b.get("text").and_then(|v| v.as_str())))
            .filter(|s| !s.is_empty())
            .map(String::from);
         let mut err_out: Option<String> = None;
         HELD.with(|h| {
            if let Some(ref mut held) = *h.borrow_mut() {
               if held.voice_status.is_none() && text.is_some() {
                  match add_voice_status() {
                     Ok(vs) => held.voice_status = Some(vs),
                     Err(e) => err_out = Some(e.name().to_owned()),
                  }
               }
               if let Some(ref vs) = held.voice_status {
                  vs.update(text.as_deref());
               }
            }
         });
         match err_out {
            Some(e) => serde_json::json!({ "ok": false, "error": e }),
            None => serde_json::json!({ "ok": true }),
         }
      },
      "IMPORT_FONT" => match appearance::import_font().await {
         Ok(imported) => serde_json::json!({ "ok": true, "imported": imported }),
         Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
      },
      "SET_FACE" => {
         let raw = item.get("body").and_then(|b| b.get("face")).and_then(|v| v.as_str()).unwrap_or("");
         let face = match raw {
            "discord" => appearance::Face::Discord,
            "system" => appearance::Face::System,
            "imported" => appearance::Face::Imported,
            _ => return Some(serde_json::json!({ "ok": false, "error": "Invalid face (expected discord, system, or imported)" })),
         };
         match appearance::set_face(face).await {
            Ok(()) => serde_json::json!({ "ok": true, "face": raw }),
            Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
         }
      },
      "RESTART_DISCORD" => match appearance::restart() {
         Ok(()) => serde_json::json!({ "ok": true }),
         Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
      },
      "SOUND_USE_IMPORTED" => {
         let name = item.get("body").and_then(|b| b.get("name")).and_then(|v| v.as_str()).unwrap_or("");
         if name.is_empty() {
            return Some(serde_json::json!({ "ok": false, "error": "Missing sound name" }));
         }
         match sounds::use_imported(name) {
            Ok(held_sound) => {
               HELD.with(|h| {
                  if let Some(ref mut held) = *h.borrow_mut() {
                     held.imported_sounds.retain(|(k, _)| k != name);
                     held.imported_sounds.push((name.to_owned(), held_sound));
                  }
               });
               serde_json::json!({ "ok": true, "name": name })
            },
            Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
         }
      },
      "SOUND_IMPORT_FILE" => {
         let name = item.get("body").and_then(|b| b.get("name")).and_then(|v| v.as_str()).unwrap_or("");
         if name.is_empty() {
            return Some(serde_json::json!({ "ok": false, "error": "Missing sound name" }));
         }
         match sounds::import_file(name.to_string()).await {
            Ok(imported) => serde_json::json!({ "ok": true, "name": name, "imported": imported }),
            Err(e) => serde_json::json!({ "ok": false, "error": format!("{e:?}") }),
         }
      },
      _ => return None,
   };
   Some(res)
}
