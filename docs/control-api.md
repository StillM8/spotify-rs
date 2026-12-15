# Sillypee local control API v1

Sillypee can expose its current playback state and accept a fixed set of transport controls. Build a
Home Assistant automation, a keyboard launcher, or a separate plugin that calls the API without
running code inside Sillypee.

## Enable it

The listener is off by default. Create a private token file once, then start Sillypee with the path. On
a Unix shell with OpenSSL installed:

```sh
RUNE_TOKEN_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/rune"
mkdir -p "$RUNE_TOKEN_DIR"
(umask 077; set -C; openssl rand -hex 32 > "$RUNE_TOKEN_DIR/control.token")
export RUNE_CONTROL_TOKEN_FILE="$RUNE_TOKEN_DIR/control.token"
cargo run --locked
```

The API binds only to `127.0.0.1:5589`. To change the port, set `RUNE_CONTROL_PORT` before
starting Sillypee. The token file must be private (`0600` on Unix) and contain 32–128 URL-safe ASCII
characters with an optional trailing newline. Use the random generator, not a phrase or a Spotify
login. Keep the file outside your repository. Restart Sillypee with a new private file to rotate the
token, or with `RUNE_CONTROL_TOKEN_FILE` unset to turn the API off. Only the file path goes into
the launch environment, not the token.

All requests require `Authorization: Bearer <control token>`. Keep the listener private: it uses
HTTP over loopback, not TLS. Both the address and port in the HTTP `Host` header must match the
listener (`localhost` or `127.0.0.1`). Requests with a browser `Origin` are rejected; call from a
local process or your server-side integration, not front-end JavaScript. Do not forward this port to
the public internet.

## Get player state

```sh
rune_curl() {
  printf 'header = "Authorization: Bearer %s"\n' "$(cat "$RUNE_CONTROL_TOKEN_FILE")" |
    curl --config - --noproxy '*' -fsS "$@"
}

rune_curl 'http://127.0.0.1:5589/v1/state'
```

Example when a file is loaded:

```json
{
  "version": 1,
  "source": "local",
  "title": "Night drive",
  "subtitle": "",
  "playing": true,
  "position_ms": 17200,
  "duration_ms": 197000,
  "shuffle": false,
  "repeat": "off",
  "can_play": true,
  "can_skip": true,
  "can_seek": true,
  "can_toggle_modes": true
}
```

`source` is `idle` or `local`; home-server playback is also reported as local. Spotify playback is not exposed. `repeat` is `off`, `all`, or `one`. Treat the
capability flags as the app's current hints, not as a guarantee the next command completes.
A track title can be personal information; avoid copying snapshots into public or long-lived logs.
Sillypee does not expose local file paths, Spotify or music-server credentials, or the control token.

## Send a playback command

```sh
rune_curl -H 'Content-Type: application/json' \
  --data '{"action":"play"}' \
  'http://127.0.0.1:5589/v1/control'
```

| `action` | Meaning |
| --- | --- |
| `play`, `pause`, `toggle` | Explicit play, explicit pause, or switch between the two |
| `next`, `previous` | Navigate the active native playback context; local uses the remembered library |
| `seek` | Seek to absolute milliseconds; include `"position_ms":12000` for 12 seconds |
| `shuffle` | Toggle shuffle for the active source |
| `repeat` | Cycle repeat mode for the active source |
| `stop` | Stop local audio |

The API controls Sillypee's own local audio, including compatible OpenSubsonic audio. Use
the capability flags: compatible progressive FLAC may advertise seek, but not skip,
shuffle or repeat. A seek request can be accepted before it completes; position remains
at the confirmed audio until the new point is ready. Unsupported streams remain read-only.
Spotify controls stay inside the app, and the API does not export Spotify data or control the
Free Web Player. There are no endpoints for launching arbitrary
files or URLs, entering account credentials, uploading music, or administering a music server.

`202 {"queued":true}` confirms only that Sillypee accepted the request into its bounded command
queue. Poll `GET /v1/state` to see state changes; an unavailable action may leave state unchanged.
Avoid automatic retries of `toggle`, `shuffle`, `repeat`, or skip requests when the outcome is
uncertain. A valid request can fail with `503` if Sillypee is still starting or the queue is full.
`401` means invalid/missing credentials, `403` an unsupported origin or host, `413` a request
that is too large, `415` a missing JSON content type, and `422` an invalid action or arguments.
Send one request per HTTP/1.1 connection with a fixed `Content-Length`; chunked uploads and
upgrades are not supported.

## Home Assistant example

Use the official [RESTful Command](https://www.home-assistant.io/integrations/rest_command/)
and [RESTful](https://www.home-assistant.io/integrations/rest/) integrations. This example
assumes that **Home Assistant's runtime can reach the API on its own loopback address**.
A separately hosted server, VM, or container has its own loopback even when on the same physical
machine. In that case use a private, encrypted tunnel you manage, terminating on a loopback port
reachable by Home Assistant. If the local tunnel port differs from Sillypee's port, preserve the Host
header `127.0.0.1:<Sillypee port>`. Do not expose an unauthenticated proxy.

Store the header in Home Assistant's [`secrets.yaml`](https://www.home-assistant.io/docs/configuration/secrets/):

```yaml
rune_control_authorization: "Bearer REPLACE_WITH_YOUR_RUNE_CONTROL_TOKEN"
```

Merge the following under the corresponding sections of `configuration.yaml`:

```yaml
rest_command:
  rune_play:
    url: "http://127.0.0.1:5589/v1/control"
    method: POST
    headers:
      authorization: !secret rune_control_authorization
    content_type: "application/json"
    payload: '{"action":"play"}'
  rune_pause:
    url: "http://127.0.0.1:5589/v1/control"
    method: POST
    headers:
      authorization: !secret rune_control_authorization
    content_type: "application/json"
    payload: '{"action":"pause"}'

rest:
  - resource: "http://127.0.0.1:5589/v1/state"
    scan_interval: 10
    headers:
      authorization: !secret rune_control_authorization
    sensor:
      - name: "Sillypee Playback"
        value_template: "{{ 'playing' if value_json.playing else 'paused' if value_json.source != 'idle' else 'idle' }}"
        json_attributes:
          - title
          - source
          - position_ms
```

After validating and reloading the configuration, call `rest_command.rune_play` or
`rest_command.rune_pause` from Developer Tools → Actions or a Home Assistant automation.
This is a YAML example, not a packaged or installed Home Assistant integration.
