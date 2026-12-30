# Church Show on the local network

This is the contract a companion app (for example the Church Show mobile app)
can rely on. Everything here is off until the operator turns it on in
**Settings → Remote**, except that Church Show always listens for
[sync servers](#sync-servers). Listening sends nothing.

## Settings that control it

| Setting | What it does |
|---|---|
| Share on local network | Master switch. Off = nothing below is announced. |
| Other Church Show computers | UDP presence (below); the computer shows under **Network** in other copies' sidebars, where its playlists can be browsed and played (starts the remote service; the PIN protects playing). |
| The mobile app | Starts the remote-control server and advertises it with Bonjour. |
| PIN | Control requests always carry the PIN (since 0.54.1 it can't be turned off). Empty = a new random PIN each start. |

## Finding a computer

### Bonjour (what the mobile app should use)

- Service type: `_openpresenter._tcp`, domain `local.`
- Instance name: the computer name from Settings (or the Mac's name)
- Port: the remote-control HTTP port (1025 unless taken; the next free port up to +9 is used)
- TXT record:

| Key | Example | Meaning |
|---|---|---|
| `app` | `OpenPresenter` | Always this value (kept from before the rename to Church Show, so older copies and companion apps still match) |
| `v` | `1` | Protocol version |
| `pin` | `yes` / `no` | Whether control requests need a PIN |
| `id` | UUID | Stable per install (dedupe across IP changes) |
| `version` | `0.1.0` | App version |

On iOS, browse with `NWBrowser(for: .bonjour(type: "_openpresenter._tcp", domain: nil), using: .tcp)`.
The app needs `NSBonjourServices = ["_openpresenter._tcp"]` and an
`NSLocalNetworkUsageDescription` in its Info.plist.

### UDP presence (computer to computer)

Each copy with "Other Church Show computers" on broadcasts this JSON to
`255.255.255.255:47810` every 3 seconds and listens on the same port:

```json
{ "app": "OpenPresenter", "v": 1, "id": "<install uuid>", "name": "Booth Mac",
  "version": "0.1.0", "bye": false, "remote": 1025 }
```

`remote` (the remote-control port) is present when either sharing option is on. `bye: true` is sent
once when sharing is turned off or the app quits. A computer is considered
offline 12 seconds after its last announcement.

### Sync servers

A [Church Show Sync](https://github.com/rfischer1984/church-show-sync) server with Local Connections on announces
itself with a UDP broadcast to port 47810 every 5 seconds:

```json
{ "app": "ChurchShowSync", "v": 1, "id": "<server ID>", "name": "First Church", "port": 47811 }
```

`bye: true` is sent once when it stops. Anyone on the network can send announcements, so Church Show uses them only to
know where to look. While Settings → Account → Add Server… is open, it asks each address an announcement came from for
`GET /v1/hello`, over TLS 1.3 on that port (47811), and lists the servers that answer. When the operator picks one, it
shows the Server Code, which it works out from the server's key. After the operator confirms the code, Church Show
accepts only that key on the local network. A server with another key is another server, even if it gives the same ID.

Church Show trusts a server for one reason that never changes: the web address the operator typed, or the key they
confirmed. An email and a password go only there. The other way to the same server is an extra that it learns with
`GET /v1/server`, and uses only while signed in:

- A server added by its web address gives its key and its local addresses. They count only if the server at that web
  address proves the key: `GET /v1/proof?nonce=…&address=…` returns a signature, made with that key. The server at a
  local address must then have the key. A key stays until the web address clearly says no: a `404`, another key, or
  Local Connections turned off. A timeout or a busy server changes nothing.
- A server added on the local network gives its web address. Each time before Church Show starts to use that address, the
  server there has to prove the confirmed key in the same way. A proof lasts 6 minutes, and never past the computer's
  sleep.

The same server added both ways is two servers to Church Show. Each has its own sign-in and downloads.

Church Show makes no first connection to a server on the local network while it's presenting, because a Mac can ask for
permission then.

If another program uses port 47810, the list stays empty. Typing the server's address still works.

## Remote-control API (HTTP, JSON)

Base URL: `http://<host>:<port>/`, by the computer's address (or `localhost`, or a `.local` name); any other
Host gives `403` (DNS rebinding). Since 0.54.0 there is no CORS header: only this server's own pages and apps
(which don't use CORS) read its answers.

The PIN (6 digits since 0.54.0; older 4-digit PINs keep working): send header `X-PIN: <pin>`. Since 0.54.1 a PIN
in the address (`?pin=`) is ignored. The server listens only on localhost and the Wi-Fi or Ethernet address (not a
VPN or a second network), and moves to the new address within 10 seconds when the computer changes networks (the QR code follows). A wrong PIN gives `401`. After 5 wrong
tries an address is locked out for 30 seconds, doubling each time up to 1 hour (`429`). Since 0.83.1 a wrong PIN
on a read counts too: public reads still answer (as if no PIN was sent), private ones give `401` or `429`. `POST /api/auth` with the
right PIN also signs the device in: a `cs_session` cookie (HttpOnly, SameSite=Strict) good for 12 hours, which
private reads and pictures accept instead of the header.

Three levels:
- **Public** (no PIN): the Lyrics page, `/api/lyrics`, `/api/state` (without the stage message), `/version`,
  `/v1/status/layers`, the live deck (without notes) and live pictures.
- **Signed in** (PIN header or session; or no PIN set): everything below marked private.
- **Control** (PIN, when required): the commands.

When only a lyrics QR code started the server (the Remote is off), private reads and the shared playlist lists give
`403`, and controls are refused.

### Read

| Request | Returns |
|---|---|
| `GET /api/state?since=<version>` | Live state. Long-polls up to ~25 s until `version` > `since`. |
| `GET /api/slides` | Every slide of the live presentation or playlist (private) |
| `GET /stage` | A ready-made stage display page |
| `GET /api/playlists` | This computer's Church Show playlists: `[{ name, items: [{ name }] }]` (only while the Remote is on) |
| `GET /api/services` | Services and playlists for the phone Remote: `[{ src, name, date, time, service, current, sections, items }]` (private) |
| `GET /api/deck?src=<src>` | A service's (or the live deck's) slides: `{ title, items, slides: [{ index, item, group, text, notes, section }] }` (private; the live deck is public without notes) |
| `GET /api/thumb?src=<src>&i=<n>&w=<px>` | A slide's picture (PNG), as the workspace draws it (private; live pictures are public) |
| `GET /lyrics` | The congregation's Lyrics page (no PIN, words only) |
| `GET /api/lyrics` | `{ service, songs: [{ title, author, rights, section, parts: [{ label, first, lines }] }], live: { song, slide } \| null }`: every song in the live service (else today's Current one, else the next upcoming), Main's and every lane's, each once |

`src` there is a service or playlist (`op:<id>`) or whatever is live now (live state's `src`); anything else gives `404`.

Live state:

```json
{ "version": 12, "title": "Sunday", "src": "op:…", "items": ["Welcome", "John 3:16-18 (KJV)"],
  "index": 3, "item": 1, "shown": 3, "slide_cleared": false, "black": false,
  "media": "loop.mp4", "media_is_video": true, "audio": false, "paused": false,
  "video_position": 12.5, "video_duration": 30.0, "status": "…", "pin_required": true }
```

Slide: `{ index, item, group, color: "#rrggbb"|null, text, notes, uuid, media: "video"|"audio"|"image"|null }`

### Control (PIN when required)

| Request | Action |
|---|---|
| `POST /api/auth` | `204` if the PIN is right (use it to check a PIN) |
| `POST /api/phone` | PIN: `204` if this browser is an allowed phone, else `202 {wait}` and the computer asks the operator; `503` if too many phones are waiting, `403` for a minute after Don't Allow. Browsers (they send Origin or Referer) need an allowed phone for every control (`/api/cmd`, `/api/open`, `/api/play`, `/v1/trigger`, `/v1/presentation/*/next` and `previous`, `/v1/clear`); apps don't |
| `GET /api/phone/wait?id=` | No PIN (the id is the secret): `202` waiting, `204` + `cs_phone` cookie (allowed; asking again gives the same cookie until the wait runs out), `403` (not allowed), `404` (ran out) |
| `POST /api/cmd/next` / `prev` | Next / previous slide |
| `POST /api/cmd/go/<n>` | Show slide `n` (0-based) |
| `POST /api/cmd/item/<n>` | First slide of playlist item `n` |
| `POST /api/cmd/next_item` / `prev_item` | Next / previous playlist item |
| `POST /api/cmd/clear_all` / `clear_slide` / `clear_media` / `clear_audio` | Clears |
| `POST /api/cmd/black` | Black (toggle) |
| `POST /api/cmd/pause` / `restart` | Video pause/play, restart |
| `POST /api/open?src=<src>&slide=<n>` | Makes `src` (as above) live at slide `n` |
| `POST /api/play/<playlist>/<item>` | Open playlist number `playlist` (index into `/api/playlists`) and show item `item` |

Responses: `204` done, `401` wrong or missing PIN, `429` locked out, `503` the
show has quit, `404` unknown.

## Requests to the sync server

Church Show makes these only while you're signed in to a sync server (Settings → Account), over the
connection to that server.

- Library and team changes are checked every 30 seconds.
- Between those checks, Church Show keeps one request open: `GET /v1/wait?since=<marker>&seconds=50`. The server
  answers as soon as something may be new, or after 50 seconds. The answer has four fields: `marker`, `library`,
  `teams` and `releases`. It never has the change itself. Church Show then runs its normal check, at most once every
  3 seconds for each kind.
- A server from before Church Show Sync 0.23.0 answers `404`. Church Show asks it again after an hour.
- After a lost connection, Church Show waits 2 seconds and tries again. Each wait is twice as long as the last, up to
  60 seconds.
- `releases` leads to an update check at a random moment within a minute, if automatic update checks are on and the
  sync server is also this copy's update server. The first answer after signing in doesn't count, because Church Show
  checks at launch.

A firewall or proxy between Church Show and the server must allow a request to stay open for 50 seconds. If it
doesn't, changes still arrive at the 30-second check.

## Not yet

- Editing slides or playlists from another device. The editing API exists only
  on `127.0.0.1` for the app's own window; a networked version will need
  pairing/auth beyond the 6-digit PIN.
- Browsing another computer's presentations (only its Church Show playlists are shared).
- Turning the remote server off without restarting the app (switching the
  mobile option off stops advertising, but the server stays up until quit).
