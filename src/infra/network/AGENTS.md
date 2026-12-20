### The IoEvent pump: source routing and the service lane

`runtime/pump.rs::start_tokio` drains IoEvents serially. The structural gates, all
worth knowing before adding an event:

- **Source routing**: playback is routed by URI scheme *before* the network
  handler, in this order: `route_queue_event` → `route_youtube_event`
  (`youtube:`, `soundcloud:`, `bandcamp:`) → `Network::handle_network_event`.
  This is what keeps `infra/network/` limited to the app's own services
  (lyrics, friends, stats, announcements, cover art, tool calls).
  With a decoded player or the play queue slot active, an explicit start goes
  straight to its destination, which retires the old sessions and queue slot once
  its replacement is ready.
- **Claim gate**: before the routers, `start_playback_has_taker` drops a
  `StartPlayback` whose URI scheme (`core::queue::queue_item_source`) names no
  compiled-in source, or that names nothing at all. The routers' foreign-start
  teardown arms therefore only run for a real source-to-source handoff.
- **Service lane**: `Network::runs_on_service_lane` lists events that run on a
  detached task so slow, source-agnostic work cannot head-of-line-block the serial
  pump. The service lane's `Network` is a throwaway (`Network::new(&app)`) and the
  handler must not touch `Network` state.
  A new IoEvent is either a service-lane event, a source router event, or a
  plain network event; classify it against `runs_on_service_lane` and, for
  playback, against the routers.
