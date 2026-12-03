# SlimeDisplay Server API

This document describes the HTTP and WebSocket APIs implemented by the Rust server.

## 1. Base URL

The default HTTP server address is `127.0.0.1:8080`. The address can be changed with `SLIMEDISPLAY_HTTP_ADDR`.

```text
http://<host>:<port>
```

Unless a token is provided through `SLIMEDISPLAY_TOKEN`, the server generates one at startup and prints it to the server log.

## 2. Authentication

Privileged HTTP endpoints require a bearer token:

```http
Authorization: Bearer <token>
```

The WebSocket signaling endpoint uses the same token as a query parameter because browsers cannot set the `Authorization` header during a WebSocket upgrade:

```text
/ws/signaling?token=<token>
```

Authentication failures return:

```json
{
  "error": "unauthorized"
}
```

## 3. Common Error Format

Most HTTP handler errors use the following JSON response:

```json
{
  "error": "<error message>"
}
```

| Status | Meaning |
|---|---|
| `401 Unauthorized` | Missing or invalid credentials |
| `409 Conflict` | Operation is invalid in the current display state |
| `500 Internal Server Error` | Native library or server operation failed |

## 4. HTTP Endpoints

### 4.1 Root Page

```http
GET /
```

Returns the built-in test and control HTML page.

**Response**

- `200 OK`
- `Content-Type: text/html`

### 4.2 Health

```http
GET /api/health
```

Checks whether the HTTP server is running.

**Authentication:** Not required

**Response**

```json
{
  "status": "ok"
}
```

### 4.3 Device Information

```http
GET /api/device
```

Returns server and native library information.

**Authentication:** Not required

**Response**

```json
{
  "name": "SlimeDisplay",
  "server_id": "9fd4bd2c-4c34-4d7e-a1a8-0a8b5f5e7f43",
  "protocol_version": "1",
  "library_version": 1
}
```

| Field | Type | Description |
|---|---|---|
| `name` | `string` | Configured device name |
| `server_id` | `string` | Unique server identifier |
| `protocol_version` | `string` | SlimeDisplay protocol version |
| `library_version` | `integer \| null` | Native library version, if available |

### 4.4 Display Status

```http
GET /api/display
```

Returns the current virtual display lifecycle state.

**Authentication:** Not required

**Response**

```json
{
  "state": "DisplayReady",
  "info": {
    "id": 1,
    "width": 1920,
    "height": 1080,
    "refresh_rate": 60
  }
}
```

Possible `state` values:

| Value | Description |
|---|---|
| `Uninitialized` | Native handle does not exist |
| `Created` | Native handle exists, but no virtual display exists |
| `DisplayReady` | Virtual display exists and is idle |
| `Capturing` | Capture is running; encoder rollback state |
| `Encoding` | Capture and encoding are running |
| `Stopped` | Native handle has been released |

`info` is `null` when no virtual display exists.

### 4.5 Create Display

```http
POST /api/display
Authorization: Bearer <token>
Content-Type: application/json
```

Creates a virtual display.

**Request**

```json
{
  "width": 1920,
  "height": 1080,
  "fps": 60
}
```

| Field | Type | Default | Description |
|---|---|---|---|
| `width` | `integer` | `1920` | Requested display width |
| `height` | `integer` | `1080` | Requested display height |
| `fps` | `integer` | `60` | Requested refresh/frame rate |

The JSON body fields are optional because the server type has defaults.

**Response**

`200 OK`

```json
{
  "id": 1,
  "width": 1920,
  "height": 1080,
  "refresh_rate": 60
}
```

**Errors**

- `401 Unauthorized`: Missing or invalid token
- `409 Conflict`: Display cannot be created in the current state
- `500 Internal Server Error`: Native operation failed

### 4.6 Destroy Display

```http
DELETE /api/display
Authorization: Bearer <token>
```

Destroys the virtual display and stops its active stream when applicable.

**Response**

- `204 No Content`

**Errors**

- `401 Unauthorized`: Missing or invalid token
- `409 Conflict`: Display cannot be destroyed in the current state
- `500 Internal Server Error`: Native operation failed

### 4.7 Start Stream

```http
POST /api/stream/start
Authorization: Bearer <token>
```

Starts capture and encoding for the virtual display.

**Response**

- `204 No Content`

**Errors**

- `401 Unauthorized`: Missing or invalid token
- `409 Conflict`: Stream cannot be started in the current state
- `500 Internal Server Error`: Native operation failed

### 4.8 Stop Stream

```http
POST /api/stream/stop
Authorization: Bearer <token>
```

Stops capture and encoding.

**Response**

- `204 No Content`

**Errors**

- `401 Unauthorized`: Missing or invalid token
- `409 Conflict`: Stream cannot be stopped in the current state
- `500 Internal Server Error`: Native operation failed

### 4.9 List Sessions

```http
GET /api/sessions
Authorization: Bearer <token>
```

Returns active WebRTC peer sessions.

**Response**

```json
[
  {
    "session_id": "f8b0b95e-65d6-4e3a-8b8e-a6acb20f9f30",
    "state": "connected"
  }
]
```

Possible `state` values:

| Value | Description |
|---|---|
| `new` | Session created, offer not received |
| `negotiating` | SDP or ICE negotiation is in progress |
| `connected` | WebRTC peer connection is connected |
| `closed` | Session is closed |

**Errors**

- `401 Unauthorized`: Missing or invalid token

## 5. WebSocket Signaling

```text
WS /ws/signaling?token=<token>
```

This endpoint is for WebRTC signaling and session control only. Video and audio frames are delivered through the WebRTC peer connection, not through this WebSocket.

**Upgrade failure**

- `401 Unauthorized`: Missing or invalid token

### 5.1 Message Format

Messages use JSON with a `type` field using `kebab-case`.

#### Create Session

Client request:

```json
{
  "type": "session-create"
}
```

Server response:

```json
{
  "type": "session-create",
  "session_id": "f8b0b95e-65d6-4e3a-8b8e-a6acb20f9f30"
}
```

#### Close Session

Client request:

```json
{
  "type": "session-close",
  "session_id": "<session_id>"
}
```

The server does not send a normal acknowledgement for a close request.

#### Send Offer

Client request:

```json
{
  "type": "offer",
  "session_id": "<session_id>",
  "sdp": "<SDP offer>"
}
```

Server response:

```json
{
  "type": "answer",
  "session_id": "<session_id>",
  "sdp": "<SDP answer>"
}
```

#### Send ICE Candidate

Client or server message:

```json
{
  "type": "ice-candidate",
  "session_id": "<session_id>",
  "candidate": "<ICE candidate>",
  "sdp_mid": "0",
  "sdp_mline_index": 0
}
```

Both `sdp_mid` and `sdp_mline_index` are optional.

#### Error

Server response:

```json
{
  "type": "error",
  "session_id": "<session_id>",
  "message": "<error message>"
}
```

`session_id` is omitted when it is not applicable.

Invalid binary or malformed text messages produce an error message rather than a binary response.
