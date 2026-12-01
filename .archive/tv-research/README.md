# TV project archive (2026-12-01)

Mack scoped the TV work back to "just open Bloomberg live TV" on 2026-12-01 ~10:17.
This branch keeps everything that was built or researched beyond that, so it can be
revived. `main` keeps the reduced version.

## What lived here
- `dot_config/tv/picker/` — the full TV Picker (resident Swift popup, hyper+y):
  TV list → per-TV page with Now playing card, remote bar (power/mute/vol/play/home),
  favorites, all apps/inputs with filter. The round-4 work in progress (app drill-in
  pages `Browse.swift`, universal search, pins, thumbnails + fixtures) is UNFINISHED
  and UNREVIEWED — the agent was stopped mid-way ("Now the fixture JSON").
  Committed + reviewed state of the picker before round 4 is main@a9ed896.
- `.archive/tv-research/` — research prototypes (stdlib Python) and probe logs.

## Verified findings (Beta Theta TV, TCL Roku, Roku OS 16.0.4)
- ECP on :8060; the TV 403s hostname Host headers → always address by IP.
- "Control by mobile apps" was Limited (keypress + launch still worked; queries 403);
  set to Enabled on 2026-12-01 → all queries work.
- Developer-only queries (app-ui, sgnodes, r2d2-bitmaps) need developer mode (off).
- Bloomberg app 54000: no deep link to live. Recipe: launch → wait ~11-12 s
  (5 s too short) → Down, Select → media-player state=play + is_live=true.
- YouTube 837: `launch/837?contentId=<videoId>` plays videos AND live streams
  directly (8-13 s cold); `input/837?contentId=<vid>&mediaType=video|live` switches
  in 2-3 s when YouTube is running. Playlist/channel ids don't play. YouTube never
  reports is_live; take LIVE from the catalog. Catalog without key/login: innertube
  JSON (search p50 ~1.07 s; resolve_url ~0.12 s), suggest API 0.2 s, oEmbed 0.18 s.
  Prototype: `.archive/tv-research/youtube/yt.py`.
- ESPN 34376: NO deep link or key recipe started playback (airing UUID mediaType=live,
  eventId sportsEvent, VOD shortFormVideo, blind keys) — app likely not signed in
  (unconfirmed). Data: site.api.espn.com scoreboards (0.2-0.4 s/league), watch API
  (airing UUIDs, 0.6-1.8 s). Prototype: `.archive/tv-research/sports/sports.py`.
- CBS 619667 `contentId=live&mediaType=live` played a 73 s promo mp4, not live.
- Streaming search research (Roku `search/browse`, Netflix/HBO/Hulu/Disney/Prime
  deep links, JustWatch) was stopped before reporting; partial files in
  `.archive/tv-research/stream/` if any.
- 5 Rokus on the house LAN; Fire TVs present belong to housemates
  (Fire TV phone-app API on :8080 w/ PIN pairing is the best Fire TV door; Vega OS
  sticks have no ADB).
