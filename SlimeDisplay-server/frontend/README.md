# SlimeDisplay Control Console

`test.html` is the server-hosted control console. It shows server details,
virtual display configuration and lifecycle state, plus active WebRTC sessions.
It can create and remove a display and start or stop streaming.

The page is embedded into the Rust server at compile time and served from `/`.
Privileged operations and session listing require the server's Bearer token.
