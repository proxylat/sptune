use super::*;

impl<'a> Network<'a> {
  pub(super) async fn oembed_playlist_info(
    playlist_id: &str,
  ) -> anyhow::Result<(String, Option<String>)> {
    let url = format!(
      "https://open.spotify.com/oembed?url=https://open.spotify.com/playlist/{}",
      playlist_id
    );
    let resp: serde_json::Value = shared_http_client().get(&url).send().await?.json().await?;
    let title = resp["title"]
      .as_str()
      .map(|s| s.to_string())
      .ok_or_else(|| anyhow!("no title in oembed"))?;
    let thumb = resp["thumbnail_url"]
      .as_str()
      .filter(|s| !s.is_empty())
      .map(str::to_string);
    Ok((title, thumb))
  }

  pub(super) async fn oembed_playlist_name(playlist_id: &str) -> anyhow::Result<String> {
    Self::oembed_playlist_info(playlist_id)
      .await
      .map(|(title, _)| title)
  }

  pub(super) async fn fetch_for_you_covers(&mut self) {
    self.library_cache.ensure_loaded();
    if let Some((maps, _)) = self
      .library_cache
      .get_typed::<HashMap<String, String>>("for_you_covers")
    {
      if let Some(cached) = maps.into_iter().next() {
        let mut app = self.app.lock().await;
        for (k, v) in cached {
          app.for_you_playlist_covers.entry(k).or_insert(v);
        }
        app.mark_dirty();
      }
    }
    let missing: Vec<String> = {
      let app = self.app.lock().await;
      app
        .made_for_you_custom
        .iter()
        .filter(|(_, pid)| !app.for_you_playlist_covers.contains_key(pid))
        .map(|(_, pid)| pid.clone())
        .collect()
    };
    if missing.is_empty() {
      return;
    }
    use futures::StreamExt as _;
    let fetched: Vec<(String, String)> = futures::stream::iter(missing)
      .map(|pid| async move {
        Self::oembed_playlist_info(&pid)
          .await
          .ok()
          .and_then(|(_title, url)| url.map(|u| (pid, u)))
      })
      .buffer_unordered(8)
      .filter_map(|x| async move { x })
      .collect()
      .await;
    if fetched.is_empty() {
      return;
    }
    let snapshot: HashMap<String, String> = {
      let mut app = self.app.lock().await;
      for (pid, url) in fetched {
        app.for_you_playlist_covers.insert(pid, url);
      }
      app.mark_dirty();
      app.for_you_playlist_covers.clone()
    };
    self.library_cache.put("for_you_covers", &[snapshot], 1);
  }

  pub(super) fn parse_embed_playlist_html_with_cover(
    html: &str,
  ) -> anyhow::Result<(String, Option<String>, Page<PlaylistItem>)> {
    let marker = "id=\"__NEXT_DATA__\"";
    let start = html
      .find(marker)
      .ok_or_else(|| anyhow!("missing __NEXT_DATA__ in embed page"))?;
    let after_tag = &html[start + marker.len()..];
    let gt = after_tag
      .find('>')
      .ok_or_else(|| anyhow!("malformed __NEXT_DATA__ tag"))?;
    let rest = &after_tag[gt + 1..];
    let end = rest
      .find("</script>")
      .ok_or_else(|| anyhow!("unterminated __NEXT_DATA__ script"))?;
    let root: serde_json::Value = serde_json::from_str(&rest[..end])?;
    let entity = &root["props"]["pageProps"]["state"]["data"]["entity"];
    let name = entity["name"].as_str().unwrap_or_default().to_string();
    let playlist_cover = entity["coverArt"]["sources"]
      .as_array()
      .and_then(|arr| {
        arr
          .iter()
          .filter_map(|s| {
            s["url"]
              .as_str()
              .map(|u| (u, s["width"].as_u64().unwrap_or(300)))
          })
          .min_by_key(|(_, w)| if *w >= 64 { *w } else { u64::MAX })
          .map(|(u, _)| u.to_string())
      })
      .or_else(|| {
        entity["visualIdentity"]["image"]
          .as_array()
          .and_then(|arr| {
            arr
              .iter()
              .filter_map(|s| {
                s["url"]
                  .as_str()
                  .map(|u| (u, s["maxWidth"].as_u64().unwrap_or(300)))
              })
              .min_by_key(|(_, w)| if *w >= 64 { *w } else { u64::MAX })
              .map(|(u, _)| u.to_string())
          })
      })
      .or_else(|| {
        entity["images"]
          .as_array()
          .and_then(|arr| arr.first())
          .and_then(|s| s["url"].as_str().map(str::to_string))
      });
    let list = entity["trackList"]
      .as_array()
      .ok_or_else(|| anyhow!("no trackList in embed payload"))?;

    let mut items = Vec::with_capacity(list.len());
    for (idx, entry) in list.iter().enumerate() {
      let uri = match entry["uri"].as_str() {
        Some(u) if u.starts_with("spotify:track:") => u,
        _ => continue,
      };
      let track_id = &uri["spotify:track:".len()..];
      if track_id.is_empty() {
        continue;
      }
      let title = entry["title"].as_str().unwrap_or_default();
      let subtitle = entry["subtitle"].as_str().unwrap_or_default();
      let artists: Vec<serde_json::Value> = subtitle
        .split(',')
        .map(|a| a.trim_matches(|c: char| c.is_whitespace() || c == '\u{00a0}'))
        .filter(|a| !a.is_empty())
        .map(|a| {
          serde_json::json!({
            "external_urls": {},
            "href": null,
            "id": null,
            "name": a
          })
        })
        .collect();
      let duration_ms = entry["duration"].as_i64().unwrap_or(0);
      let explicit = entry["isExplicit"].as_bool().unwrap_or(false);
      let is_playable = entry["isPlayable"].as_bool().unwrap_or(true);
      let track_cover = entry["coverArt"]["sources"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|s| s["url"].as_str())
        .map(str::to_string)
        .or_else(|| playlist_cover.clone());
      let images_json: Vec<serde_json::Value> = track_cover
        .into_iter()
        .map(|url| serde_json::json!({ "url": url, "width": 300, "height": 300 }))
        .collect();
      let track_json = serde_json::json!({
        "album": {
          "album_type": null,
          "artists": artists,
          "available_markets": [],
          "external_urls": {},
          "href": null,
          "id": null,
          "images": images_json,
          "name": "",
          "release_date": null,
          "release_date_precision": null
        },
        "artists": artists,
        "available_markets": [],
        "disc_number": 1,
        "duration_ms": duration_ms,
        "explicit": explicit,
        "external_ids": {},
        "external_urls": { "spotify": format!("https://open.spotify.com/track/{track_id}") },
        "href": null,
        "id": track_id,
        "is_local": false,
        "is_playable": is_playable,
        "name": title,
        "popularity": 0,
        "preview_url": null,
        "track_number": (idx + 1) as u32,
        "type": "track",
        "uri": uri
      });
      let item_json = serde_json::json!({
        "added_at": null,
        "added_by": null,
        "is_local": false,
        "item": track_json
      });
      if let Ok(item) = serde_json::from_value::<PlaylistItem>(item_json) {
        items.push(item);
      }
    }
    let total = items.len() as u32;
    let page = Page {
      href: String::new(),
      items,
      limit: total,
      next: None,
      offset: 0,
      previous: None,
      total,
    };
    Ok((name, playlist_cover, page))
  }

  pub(super) async fn fetch_embed_playlist(
    playlist_id: &str,
  ) -> anyhow::Result<(String, Option<String>, Page<PlaylistItem>)> {
    let url = format!("https://open.spotify.com/embed/playlist/{playlist_id}");
    let html = shared_http_client().get(&url).send().await?.text().await?;
    let (name, mut cover, mut page) = Self::parse_embed_playlist_html_with_cover(&html)?;
    if cover.is_none() {
      cover = Self::oembed_playlist_info(playlist_id)
        .await
        .ok()
        .and_then(|(_, thumb)| thumb);
      if let Some(ref url) = cover {
        for item in &mut page.items {
          if let Some(PlayableItem::Track(t)) = item.item.as_mut() {
            if t.album.images.is_empty() {
              t.album.images.push(rspotify::model::Image {
                url: url.clone(),
                height: Some(300),
                width: Some(300),
              });
            }
          }
        }
      }
    }
    Ok((name, cover, page))
  }

  /// Hydrate real per-track album covers for embed-parsed playlists via
  /// Spotify's public oEmbed endpoint (bounded concurrency, zero Web API quota).
  pub(super) async fn hydrate_embed_track_metadata(&mut self, page: &mut Page<PlaylistItem>) {
    use futures::stream::{self, StreamExt};
    let ids: Vec<String> = page
      .items
      .iter()
      .filter_map(|item| match item.item.as_ref() {
        Some(PlayableItem::Track(t)) => t.id.as_ref().map(|id| id.id().to_string()),
        _ => None,
      })
      .collect();
    if ids.is_empty() {
      return;
    }
    let client = shared_http_client();
    let fetched: Vec<(String, Option<String>)> = stream::iter(ids)
      .map(|id| {
        let client = client.clone();
        async move {
          let url =
            format!("https://open.spotify.com/oembed?url=https://open.spotify.com/track/{id}");
          let thumb = match client.get(&url).send().await {
            Ok(resp) => resp
              .json::<serde_json::Value>()
              .await
              .ok()
              .and_then(|v| v["thumbnail_url"].as_str().map(str::to_string)),
            Err(_) => None,
          };
          (id, thumb)
        }
      })
      .buffer_unordered(8)
      .collect()
      .await;
    let by_id: std::collections::HashMap<String, String> = fetched
      .into_iter()
      .filter_map(|(id, thumb)| thumb.map(|u| (id, u)))
      .collect();
    if by_id.is_empty() {
      return;
    }
    for item in &mut page.items {
      if let Some(PlayableItem::Track(t)) = item.item.as_mut() {
        let Some(key) = t.id.as_ref().map(|id| id.id().to_string()) else {
          continue;
        };
        if let Some(url) = by_id.get(&key) {
          t.album.images = vec![rspotify::model::Image {
            url: url.clone(),
            height: Some(300),
            width: Some(300),
          }];
        }
      }
    }
  }

  pub(super) async fn get_made_for_you_playlist_tracks(
    &mut self,
    playlist_id: String,
    made_for_you_offset: u32,
  ) {
    if made_for_you_offset == 0 {
      let has_cached = {
        let mut pc = self.playlist_cache.write().unwrap();
        pc.ensure_playlist_loaded(&playlist_id);
        pc.lookup(&playlist_id).is_some()
      };
      if has_cached && self.serve_playlist_cache(&playlist_id).await {
        let mut name = {
          let mut app = self.app.lock().await;
          if let Some(page) = app.playlist_tracks.clone() {
            app.made_for_you_tracks = Some(page);
          }
          app
            .made_for_you_custom
            .iter()
            .find(|(_, id)| *id == playlist_id)
            .map(|(name, _)| name.clone())
            .unwrap_or_default()
        };
        if name.is_empty() || name == playlist_id {
          let resolved = self.resolve_playlist_name(&playlist_id).await;
          if !resolved.is_empty() {
            name = resolved;
          }
        }
        let mut app = self.app.lock().await;
        app.add_pasted_playlist_to_for_you(name.clone(), playlist_id.clone());
        app.playlist_view = Some((name, playlist_id.clone()));
        app.dispatch(IoEvent::ReconcilePlaylistTracks(playlist_id));
        return;
      }
    }
    match self
      .spotify
      .playlist_items_manual(
        PlaylistId::from_id_or_uri(&playlist_id).unwrap(),
        None,
        Some(Market::FromToken),
        Some(API_MAX_LIMIT),
        Some(made_for_you_offset),
      )
      .await
    {
      Ok(made_for_you_tracks) => {
        let paint = {
          let app = self.app.lock().await;
          app.track_table.context == Some(TrackTableContext::MadeForYou)
            && app
              .made_for_you_playlist_id(app.made_for_you_index)
              .as_deref()
              == Some(playlist_id.as_str())
        };
        if made_for_you_offset > 0 {
          let covered = {
            let app = self.app.lock().await;
            app
              .made_for_you_tracks
              .as_ref()
              .map(|existing| made_for_you_offset < existing.items.len() as u32)
              .unwrap_or(false)
          };
          if covered || !paint {
            self.app.lock().await.is_fetching_next_page = false;
            return;
          }
        }
        if paint {
          self
            .set_playlist_tracks_to_table(&made_for_you_tracks, made_for_you_offset > 0)
            .await;
        }

        let cache_items = made_for_you_tracks.items.clone();
        let cache_total = made_for_you_tracks.total;
        let fetched_name = if made_for_you_offset == 0 {
          Some(self.resolve_playlist_name(&playlist_id).await)
        } else {
          None
        };
        let mut app = self.app.lock().await;
        if let Some(name) = fetched_name {
          app.add_pasted_playlist_to_for_you(name.clone(), playlist_id.clone());
          if paint {
            app.active_playlist_id = Some(playlist_id.clone());
            app.playlist_view = Some((name, playlist_id.clone()));
            app.apply_saved_sort(&format!("playlist:{playlist_id}"), true);
            app.fill_target = None;
            app.made_for_you_tracks = Some(made_for_you_tracks);
          }
        } else if paint {
          if let Some(existing) = app.made_for_you_tracks.as_mut() {
            existing.items.truncate(made_for_you_offset as usize);
            existing.items.extend(made_for_you_tracks.items);
            existing.total = made_for_you_tracks.total;
          }
        }
        drop(app);
        if let Ok(mut pc) = self.playlist_cache.write() {
          pc.update(
            &playlist_id,
            cache_items,
            cache_total,
            made_for_you_offset,
            made_for_you_offset > 0,
          );
        }
        let mut app = self.app.lock().await;
        app.is_fetching_next_page = false;
        if app.get_current_route().id != RouteId::TrackTable {
          app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
        }
        self.sync_playlist_uris(&mut app);
      }
      Err(e) => {
        if made_for_you_offset == 0 && e.to_string().contains("404") {
          if let Ok((embed_name, cover_url, mut embed_page)) =
            Self::fetch_embed_playlist(&playlist_id).await
          {
            if let Some(url) = cover_url {
              self
                .app
                .lock()
                .await
                .for_you_playlist_covers
                .insert(playlist_id.clone(), url);
            }
            if !embed_page.items.is_empty() {
              self.hydrate_embed_track_metadata(&mut embed_page).await;
              let name = if embed_name.is_empty() {
                Self::oembed_playlist_name(&playlist_id)
                  .await
                  .unwrap_or_default()
              } else {
                embed_name
              };
              let paint = {
                let app = self.app.lock().await;
                app.track_table.context == Some(TrackTableContext::MadeForYou)
                  && app
                    .made_for_you_playlist_id(app.made_for_you_index)
                    .as_deref()
                    == Some(playlist_id.as_str())
              };
              if paint {
                self.set_playlist_tracks_to_table(&embed_page, false).await;
              }
              let cache_items = embed_page.items.clone();
              let cache_total = embed_page.total;
              {
                let mut app = self.app.lock().await;
                app.add_pasted_playlist_to_for_you(name.clone(), playlist_id.clone());
                if paint {
                  app.active_playlist_id = Some(playlist_id.clone());
                  app.playlist_view = Some((name, playlist_id.clone()));
                  app.apply_saved_sort(&format!("playlist:{playlist_id}"), true);
                  app.fill_target = None;
                  app.made_for_you_tracks = Some(embed_page);
                }
              }
              if let Ok(mut pc) = self.playlist_cache.write() {
                pc.update(&playlist_id, cache_items, cache_total, 0, false);
              }
              let mut app = self.app.lock().await;
              app.is_fetching_next_page = false;
              if app.get_current_route().id != RouteId::TrackTable {
                app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
              }
              self.sync_playlist_uris(&mut app);
              return;
            }
          }
          let name = Self::oembed_playlist_name(&playlist_id)
            .await
            .unwrap_or_default();
          let mut app = self.app.lock().await;
          app.add_pasted_playlist_to_for_you(name, playlist_id.clone());
          app.is_fetching_next_page = false;
          app.dispatch(IoEvent::StartPlayback(
            Some(format!("spotify:playlist:{playlist_id}")),
            None,
            None,
          ));
          return;
        }
        self
          .handle_error(anyhow!(
            "failed to load tracks of playlist '{}': {}",
            playlist_id,
            e
          ))
          .await;
        self.app.lock().await.is_fetching_next_page = false;
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parse_embed_playlist_html_extracts_name_and_tracks() {
    let html = r#"<html><head></head><body><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"name":"Daily Mix 1","trackList":[{"uri":"spotify:track:2pHPoaYwt40AETye0C6D0p","title":"HUMAN TEKK","subtitle":"wharoxmane,\u00a0Artist Two","duration":110400,"isExplicit":true,"isPlayable":true}]}}}}}}</script></body></html>"#;
    let (name, _cover, page) = Network::parse_embed_playlist_html_with_cover(html).unwrap();
    assert_eq!(name, "Daily Mix 1");
    assert_eq!(page.total, 1);
    assert_eq!(page.items.len(), 1);
    match page.items[0].item.as_ref().unwrap() {
      PlayableItem::Track(t) => {
        assert_eq!(t.name, "HUMAN TEKK");
        assert_eq!(t.artists.len(), 2);
        assert_eq!(t.artists[0].name, "wharoxmane");
        assert_eq!(t.artists[1].name, "Artist Two");
        assert!(t.explicit);
      }
      _ => panic!("expected track"),
    }
  }

  #[test]
  fn parse_embed_playlist_html_with_cover_populates_playlist_and_track_covers() {
    let html = r#"<html><head></head><body><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"name":"Daily Mix 1","coverArt":{"sources":[{"url":"https://i.scdn.co/image/cover300","width":300,"height":300}]},"trackList":[{"uri":"spotify:track:2pHPoaYwt40AETye0C6D0p","title":"HUMAN TEKK","subtitle":"wharoxmane","duration":110400,"isExplicit":false,"isPlayable":true}]}}}}}}</script></body></html>"#;
    let (name, cover, page) = Network::parse_embed_playlist_html_with_cover(html).unwrap();
    assert_eq!(name, "Daily Mix 1");
    assert_eq!(cover.as_deref(), Some("https://i.scdn.co/image/cover300"));
    match page.items[0].item.as_ref().unwrap() {
      PlayableItem::Track(t) => {
        assert_eq!(t.album.images.len(), 1);
        assert_eq!(t.album.images[0].url, "https://i.scdn.co/image/cover300");
      }
      _ => panic!("expected track"),
    }
  }

  #[test]
  fn parse_embed_playlist_html_with_cover_extracts_visual_identity_image() {
    let html = r#"<html><head></head><body><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"name":"Daily Mix 2","visualIdentity":{"image":[{"url":"https://i.scdn.co/image/vi300","maxWidth":300}]},"trackList":[{"uri":"spotify:track:2pHPoaYwt40AETye0C6D0p","title":"Track A","subtitle":"Artist A","duration":120000,"isExplicit":false,"isPlayable":true}]}}}}}}</script></body></html>"#;
    let (name, cover, page) = Network::parse_embed_playlist_html_with_cover(html).unwrap();
    assert_eq!(name, "Daily Mix 2");
    assert_eq!(cover.as_deref(), Some("https://i.scdn.co/image/vi300"));
    match page.items[0].item.as_ref().unwrap() {
      PlayableItem::Track(t) => {
        assert_eq!(t.album.images[0].url, "https://i.scdn.co/image/vi300");
      }
      _ => panic!("expected track"),
    }
  }
}
