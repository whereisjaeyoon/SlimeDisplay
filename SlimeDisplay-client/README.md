# SlimeDisplay Client

## Web Test Client

The [web-test](/Users/Patron/Desktop/SlimeDisplay/SlimeDisplay-client/web-test) page is a browser-based diagnostic client. It accepts a server IP or URL directly and tests:

- HTTP health and device information
- HTTP bearer-token authorization
- Virtual display creation
- Stream start and stop
- WebSocket signaling
- WebRTC video playback

Serve the directory locally:

```bash
cd /Users/Patron/Desktop/SlimeDisplay/SlimeDisplay-client/web-test
python3 -m http.server 3000
```

Open `http://localhost:3000`, enter the Rust server address such as `http://192.168.0.10:8080`, and enter the token configured through `SLIMEDISPLAY_TOKEN`.