# Debug Session: video-center-black-canvas

- **Status**: OPEN
- **Issue**: VideoCenter cell is `active` / canvas visible, but picture stays black; footer may show FPS
- **Date**: 2026-08-15
- **Scope**: `My_client` (VideoCenter) + `My_server` (play / MediaHub / WebSocket)
- **Related stream (repro)**: `78044090363_ch1`

## Symptoms

| Observation | Meaning |
|-------------|---------|
| Cell class `active selected` | Device assigned to slot (`videoSlots[i].device` set) |
| `canvas.player-canvas` visible | WebSocket play path (FLV would hide canvas) |
| Footer `N FPS` | Usually `diagnosisFps` from `GET /api/video/streams/{id}/stats`, **not** decoded FPS |
| Canvas pure black | No painted decoded frames (or no live stream) |
| Stats `404` for `78044090363_ch1` | Stream not in VSM/MediaHub: terminal not pushing or stream cleaned up |

## Pipeline

```
Terminal JT1078 push
  → VideoStreamManager (ingest fps)
  → MediaHub (total_frames / keyframe / subscribe)
  → WS /ws/video (JSON meta + Annex-B binary)
  → connectWebSocketStream
  → H264CanvasPlayer (WebCodecs → MSE fallback)
  → canvas.player-canvas
```

Footer FPS is measured at **ingest**, not at canvas paint.

## Confirmed Issues (by priority)

### P0 — Stream missing at hub (runtime evidence)

**Evidence (2026-08-15):**

```http
GET http://115.231.221.70:8082/api/video/streams/78044090363_ch1/stats
```

```json
{
  "code": 404,
  "data": { "stream_id": "78044090363_ch1" },
  "message": "流不存在（终端未推流或流已被清理）"
}
```

**Impact:** Frontend slot can still look “active” after a previous play click, but there is nothing to decode → black canvas.

**Check:**

1. Click play again, then immediately call `/stats` for the same `stream_id`.
2. If still 404: 0x9101 not delivered / terminal offline / wrong channel / stream GC.
3. Inspect `GET /api/video/quality-stats` for other `78044090363_ch*` channels.

---

### P1 — Frontend subscribe JSON schema mismatch (code bug)

| Side | Payload |
|------|---------|
| Client sends | `{"type":"subscribe","stream_id":"..."}` |
| Server expects (`WsMessage` tagged + content) | `{"type":"subscribe","data":{"stream_id":"..."}}` |

- **Client:** `My_client/src/views/videoCenter/webSocketStream.ts` (~L102)
- **Server:** `My_server/src/video/ws_handler.rs` (`#[serde(tag = "type", content = "data")]` ~L86–91)

Parse failure is silent (`if let Ok(ws_msg)`). Manual subscribe cannot recover when URL auto-subscribe fails.

**Fix direction:** Change client to nested `data`, and/or accept flat JSON on server.

---

### P1 — Server marks subscribed before subscribe succeeds (code bug)

- **File:** `My_server/src/video/ws_handler.rs` (~L273–274, ~L532–538)
- Push `stream_id` into `subscribed_streams` **before** async `MediaHub::subscribe` Ok.
- Auto-subscribe retries ~10 × 500ms ≈ 5s; `play_stream` may return URL before live frames exist.
- Later client subscribe hits “Already subscribed” and is ignored even if first subscribe failed.

**Impact:** Hub/ingest can later show FPS > 0 while `hub.subscriber_count == 0` → black canvas.

**Fix direction:** Mark subscribed only after Ok; clear marker on Err; allow retry while WS stays open.

---

### P2 — Footer FPS is misleading (product / diagnostics)

- `slot.fps` is initialized to `0` and **never written** from the player.
- UI: `(slot.fps || slot.diagnosisFps)` in `VideoCenter.vue`.
- `diagnosisFps` / `fps` come from ingest / hub stats (`routes/media/video.rs` `get_stream_diagnostics`).
- A/V Freeze/Skip in MediaHub can increment counters without forwarding to WS subscribers.

**Impact:** Operator sees `5FPS` and assumes canvas decode works; it may only mean hub received frames.

**Fix direction:** Sync real player FPS to slot; or label footer as “Hub FPS”; add `subscriber_count` / `broadcast_frames` to diagnosis.

---

### P2 — WebCodecs `onFrame` fires before paint (code risk)

- **File:** `My_client/src/utils/webCodecsPlayer.ts` — `onFrame` after `decoder.decode()`, not in `onDecodedFrame`.
- Raises `frameCount` / stops waiting pulse → pure black possible.
- 8s WC→MSE watchdog (`h264Player.ts`) uses `frameCount === 0` and may **not** fire.

**Fix direction:** Call `onFrame` only after a `VideoFrame` is produced (or track `paintedFrameCount` for watchdog).

---

### P3 — Codec / MSE overlay secondary risks

| Risk | Detail |
|------|--------|
| Default H264 | Empty `video_codec` from play API → treat as H264; H265 NALs drop silently |
| MSE black video | Fallback creates `<video z-index:10 background:#000>` over canvas; failed MSE = opaque black |
| Dual rAF resize | Both WC and canvas player set `canvas.width/height` → bitmap clear |

---

## Quick triage matrix

| `/stats` result | Likely cause | Next action |
|-----------------|--------------|-------------|
| `404` | No live stream for this id | Re-play; check 0x9101 / channel / quality-stats |
| `diagnosis=no_frames` | Ingest empty | Terminal / command path |
| `diagnosis=waiting_keyframe` | Frames without IDR | Wait GOP / force keyframe |
| `subscriber_count=0` + fps>0 | WS subscribe bug (P1) | Fix subscribe mark + JSON; check WS binary |
| `subscriber_count>=1` + `ok` + black | Frontend decode (P2/P3) | Try HTTP-FLV; check DevTools WS binary + OSD |

## How to read stream_id for a canvas

`stream_id` is **not** a DOM attribute on `canvas.player-canvas`.

1. DevTools → Network → WS URL: `/ws/video?token=...&stream_id=XXXX`
2. Or play response: `GET /api/video/streams/.../play` → `stream_id` / `play_url`
3. Or Vue slot: `videoSlots[selectedCell].streamId` (format `{phone_no_leading_zeros}_ch{N}`)

## Suggested fix order

1. **Ops / repro:** Confirm whether target `stream_id` exists in `/stats` at play time (P0).
2. **Server:** Only mark subscribed after success; allow retry (P1).
3. **Client:** Fix subscribe JSON shape (P1).
4. **Client:** Paint-based frame accounting + sync real FPS to slot (P2).
5. **Codec / MSE:** Surface codec + avoid opaque black overlay without frames (P3).

## Key file map

| Area | Path |
|------|------|
| Play UI / diagnosis FPS | `My_client/src/views/VideoCenter.vue` |
| WS connect / subscribe | `My_client/src/views/videoCenter/webSocketStream.ts` |
| Canvas player | `My_client/src/utils/h264Player.ts` |
| WebCodecs | `My_client/src/utils/webCodecsPlayer.ts` |
| play_stream / URLs | `My_server/src/application/services/video_service.rs` |
| WS push / subscribe | `My_server/src/video/ws_handler.rs` |
| Stats / diagnosis | `My_server/src/routes/media/video.rs` |
| Hub broadcast | `My_server/src/video/media_hub/mod.rs` |

## Notes

- Do not treat footer FPS as proof that canvas decode works.
- A black `active` cell + `/stats` 404 means fix the push/subscribe identity first, then decoder bugs.
