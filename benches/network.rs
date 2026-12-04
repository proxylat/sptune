use criterion::{criterion_group, criterion_main, Criterion};
use futures::{SinkExt, StreamExt};
use serde_json::Value;
use sptune::soloist_ws::SoloistCmd;
use std::hint::black_box;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

const SAMPLE_PLAYBACK_JSON: &str = r#"{"type":"playback_state","is_playing":true,"progress_ms":42000,"volume_percent":75,"shuffle_state":false,"repeat_state":"off","track":{"uri":"spotify:track:000001","name":"Bench Track","duration_ms":180000,"artists":[{"name":"Bench Artist"}],"album":{"name":"Bench Album"}}}"#;

fn quick() -> bool {
  std::env::var("SPTUNE_BENCH_QUICK").is_ok()
}

fn bench_network(c: &mut Criterion) {
  let rt = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .unwrap();

  // 1. Local loopback WebSocket echo server (models Soloist WS RTT).
  let ws_port = rt.block_on(async {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
      while let Ok((stream, _)) = listener.accept().await {
        tokio::spawn(async move {
          if let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await {
            while let Some(Ok(msg)) = ws.next().await {
              if msg.is_text() {
                let _ = ws
                  .send(Message::Text(SAMPLE_PLAYBACK_JSON.to_string().into()))
                  .await;
              }
            }
          }
        });
      }
    });
    port
  });

  // 2. Local loopback HTTP/1.1 keep-alive server (models Spotify API pipeline).
  let http_port = rt.block_on(async {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let body = SAMPLE_PLAYBACK_JSON;
    let resp = format!(
      "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
      body.len(),
      body
    );
    tokio::spawn(async move {
      while let Ok((mut sock, _)) = listener.accept().await {
        let resp = resp.clone();
        tokio::spawn(async move {
          let mut buf = [0u8; 1024];
          while let Ok(n) = sock.read(&mut buf).await {
            if n == 0 {
              break;
            }
            if sock.write_all(resp.as_bytes()).await.is_err() {
              break;
            }
          }
        });
      }
    });
    port
  });

  let mut group = c.benchmark_group("network");
  if quick() {
    group.measurement_time(Duration::from_secs(1));
    group.warm_up_time(Duration::from_millis(200));
  }

  // Soloist WS loopback round-trip: frame serialize -> send -> recv -> JSON parse.
  let mut ws_client = rt.block_on(async {
    let url = format!("ws://127.0.0.1:{ws_port}");
    let (ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    ws
  });

  group.bench_function("soloist_ws_rtt", |b| {
    b.iter(|| {
      rt.block_on(async {
        let frames = SoloistCmd::Seek(black_box(42_000)).to_json_frames();
        ws_client
          .send(Message::Text(frames[0].clone().into()))
          .await
          .unwrap();
        if let Some(Ok(Message::Text(txt))) = ws_client.next().await {
          let v: Value = serde_json::from_str(&txt).unwrap();
          black_box(v);
        }
      });
    });
  });

  // HTTP keep-alive loopback request + JSON decode.
  let http_client = reqwest::Client::builder()
    .pool_max_idle_per_host(4)
    .build()
    .unwrap();
  let url = format!("http://127.0.0.1:{http_port}/v1/me/player");

  group.bench_function("http_keepalive_json", |b| {
    b.iter(|| {
      rt.block_on(async {
        let resp = http_client.get(&url).send().await.unwrap();
        let v: Value = resp.json().await.unwrap();
        black_box(v);
      });
    });
  });

  group.finish();
}

criterion_group!(benches, bench_network);
criterion_main!(benches);
