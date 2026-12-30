const $ = (id) => document.getElementById(id);

const I18N = {
  ko: {
    sec_conn: "01 // 서버 연결",
    sec_display: "02 // 디스플레이 제어",
    sec_preview: "미리보기",
    sec_log: "03 // 이벤트 로그",
    lbl_server_url: "서버 주소",
    lbl_token: "관리 토큰",
    lbl_ice: "ICE 서버 (선택)",
    lbl_jitter: "브라우저 지터 버퍼 목표",
    jitter_hint: "지원 브라우저에 목표 지연을 요청합니다. 낮을수록 지연은 줄지만 프레임 손실이 늘 수 있습니다.",
    btn_check: "서버 확인",
    btn_connect: "WebRTC 연결",
    btn_disconnect: "연결 해제",
    lbl_device: "장치",
    lbl_server_id: "서버 ID",
    lbl_protocol: "프로토콜",
    lbl_library: "라이브러리",
    lbl_width: "너비",
    lbl_height: "높이",
    lbl_fps: "FPS",
    btn_create: "생성",
    btn_start_stream: "스트림 시작",
    btn_stop_stream: "스트림 정지",
    btn_fullscreen: "전체 화면",
    btn_fullscreen_exit: "전체 화면 종료",
    btn_clear_log: "지우기",
    placeholder_wait: "서버에 연결하면 영상을 표시합니다.",
    placeholder_frames: "영상 프레임을 기다리는 중…",
    status_disconnected: "미연결",
    status_checking: "확인 중",
    status_server_ok: "서버 응답",
    status_connecting: "연결 중",
    status_connected: "연결됨",
    status_failed: "연결 실패",
    status_need_token: "토큰 필요",
    status_error: "오류",
  },
  en: {
    sec_conn: "01 // SERVER CONNECTION",
    sec_display: "02 // DISPLAY CONTROL",
    sec_preview: "PREVIEW",
    sec_log: "03 // EVENT LOG",
    lbl_server_url: "Server URL",
    lbl_token: "Admin Token",
    lbl_ice: "ICE Servers (Optional)",
    lbl_jitter: "Browser Jitter Buffer Target",
    jitter_hint: "Requests a target buffer delay on supported browsers. Lower reduces latency but may drop frames.",
    btn_check: "Check Server",
    btn_connect: "Connect WebRTC",
    btn_disconnect: "Disconnect",
    lbl_device: "Device",
    lbl_server_id: "Server ID",
    lbl_protocol: "Protocol",
    lbl_library: "Library",
    lbl_width: "Width",
    lbl_height: "Height",
    lbl_fps: "FPS",
    btn_create: "Create",
    btn_start_stream: "Start Stream",
    btn_stop_stream: "Stop Stream",
    btn_fullscreen: "Fullscreen",
    btn_fullscreen_exit: "Exit Fullscreen",
    btn_clear_log: "Clear",
    placeholder_wait: "Connect to the server to view the stream.",
    placeholder_frames: "Waiting for video frames…",
    status_disconnected: "Disconnected",
    status_checking: "Checking",
    status_server_ok: "Server OK",
    status_connecting: "Connecting",
    status_connected: "Connected",
    status_failed: "Failed",
    status_need_token: "Token Required",
    status_error: "Error",
  },
};

let socket = null;
let peer = null;
let sessionId = null;
let pendingCandidates = [];
let videoFrameTimeout = null;
let receiverStatsInterval = null;
let videoReceiver = null;
let currentLang = localStorage.getItem("slimedisplay-lang") || "ko";
let currentTheme = localStorage.getItem("slimedisplay-theme") || "dark";

const ui = {
  serverUrl: $("server-url"),
  token: $("token"),
  iceServers: $("ice-servers"),
  status: $("connection-status"),
  viewer: document.querySelector(".viewer"),
  fullscreen: $("fullscreen"),
  video: $("video"),
  jitterBufferTarget: $("jitter-buffer-target"),
  receiverStats: $("receiver-stats"),
  placeholder: $("video-placeholder"),
  log: $("log"),
};

const queryParams = new URLSearchParams(location.search);
const urlToken = queryParams.get("token");
const defaultServerUrl =
  location.protocol.startsWith("http") && location.pathname.startsWith("/client")
    ? location.origin
    : ui.serverUrl.value;
ui.serverUrl.value = localStorage.getItem("slimedisplay-server-url") || defaultServerUrl;
ui.token.value = urlToken || localStorage.getItem("slimedisplay-test-token") || "";
if (urlToken) {
  localStorage.setItem("slimedisplay-test-token", urlToken);
}

function t(key) {
  return I18N[currentLang][key] ?? key;
}

function applyTheme(theme) {
  currentTheme = theme === "light" ? "light" : "dark";
  document.documentElement.setAttribute("data-theme", currentTheme);
  localStorage.setItem("slimedisplay-theme", currentTheme);
  $("theme-dark").classList.toggle("active", currentTheme === "dark");
  $("theme-light").classList.toggle("active", currentTheme === "light");
}

function applyLang(lang) {
  currentLang = lang === "en" ? "en" : "ko";
  document.documentElement.lang = currentLang;
  localStorage.setItem("slimedisplay-lang", currentLang);
  $("lang-ko").classList.toggle("active", currentLang === "ko");
  $("lang-en").classList.toggle("active", currentLang === "en");
  document.querySelectorAll("[data-i18n]").forEach((el) => {
    el.textContent = t(el.dataset.i18n);
  });
  updateFullscreenButton();
  if (!peer) setStatus(t("status_disconnected"));
}

function saveSettings() {
  localStorage.setItem("slimedisplay-server-url", ui.serverUrl.value.trim());
  localStorage.setItem("slimedisplay-test-token", ui.token.value.trim());
}

function normalizeServerUrl() {
  const value = ui.serverUrl.value.trim();
  if (!value) throw new Error(currentLang === "ko" ? "서버 주소를 입력하세요." : "Enter server URL.");
  const url = new URL(value.includes("://") ? value : `http://${value}`);
  url.pathname = "";
  url.search = "";
  url.hash = "";
  return url;
}

function setStatus(text, kind = "") {
  ui.status.textContent = text;
  ui.status.className = `status ${kind}`.trim();
}

function log(message) {
  const time = new Date().toLocaleTimeString();
  ui.log.textContent = `[${time}] ${message}\n${ui.log.textContent}`;
}

async function api(path, options = {}) {
  const server = normalizeServerUrl();
  const headers = new Headers(options.headers || {});
  if (options.body) headers.set("Content-Type", "application/json");
  if (options.auth) {
    const token = ui.token.value.trim();
    if (!token) throw new Error(currentLang === "ko" ? "관리 토큰을 입력하세요." : "Enter admin token.");
    headers.set("Authorization", `Bearer ${token}`);
  }

  const response = await fetch(`${server.origin}${path}`, { ...options, headers });
  if (!response.ok) {
    let message = `${response.status} ${response.statusText}`;
    try {
      const body = await response.json();
      if (body.error) message = body.error;
    } catch {}
    throw new Error(message);
  }
  if (response.status === 204) return null;
  return response.json();
}

async function checkServer() {
  saveSettings();
  setStatus(t("status_checking"));
  try {
    await api("/api/health");
    const device = await api("/api/device");
    $("device-name").textContent = device.name;
    $("server-id").textContent = device.server_id;
    $("protocol-version").textContent = device.protocol_version;
    $("library-version").textContent = device.library_version ?? "—";
    setStatus(t("status_server_ok"));
    await refreshDisplay();
    log(currentLang === "ko" ? "서버 연결 확인 완료" : "Server check OK");
  } catch (error) {
    setStatus(t("status_failed"), "error");
    log(`${currentLang === "ko" ? "서버 확인 실패" : "Server check failed"}: ${error.message}`);
  }
}

async function refreshDisplay() {
  try {
    const status = await api("/api/display");
    let detail = status.state;
    if (status.info) {
      detail += ` · ${status.info.width}×${status.info.height} · ${status.info.refresh_rate}Hz`;
    }
    $("display-status").textContent = detail;
  } catch (error) {
    $("display-status").textContent = error.message;
  }
}

async function createDisplay() {
  try {
    const display = await api("/api/display", {
      method: "POST",
      auth: true,
      body: JSON.stringify({
        width: Number($("width").value),
        height: Number($("height").value),
        fps: Number($("fps").value),
      }),
    });
    $("display-status").textContent = `DisplayReady · ${display.width}×${display.height} · ${display.refresh_rate}Hz`;
    log(currentLang === "ko" ? "가상 디스플레이 생성 완료" : "Virtual display created");
  } catch (error) {
    log(`${currentLang === "ko" ? "디스플레이 생성 실패" : "Create display failed"}: ${error.message}`);
  }
}

async function controlStream(action) {
  try {
    await api(`/api/stream/${action}`, { method: "POST", auth: true });
    log(`Stream ${action} OK`);
    await refreshDisplay();
  } catch (error) {
    log(`Stream ${action} failed: ${error.message}`);
  }
}

function signalingUrl() {
  const server = normalizeServerUrl();
  const protocol = server.protocol === "https:" ? "wss:" : "ws:";
  const token = encodeURIComponent(ui.token.value.trim());
  return `${protocol}//${server.host}/ws/signaling?token=${token}`;
}

function rtcConfiguration() {
  const urls = ui.iceServers.value
    .split(",")
    .map((value) => value.trim())
    .filter(Boolean);
  return urls.length ? { iceServers: [{ urls }] } : undefined;
}

function closeSession(sendClose = true) {
  if (sendClose && socket?.readyState === WebSocket.OPEN && sessionId) {
    socket.send(JSON.stringify({ type: "session-close", session_id: sessionId }));
  }
  peer?.close();
  peer = null;
  sessionId = null;
  pendingCandidates = [];
  clearTimeout(videoFrameTimeout);
  videoFrameTimeout = null;
  clearInterval(receiverStatsInterval);
  receiverStatsInterval = null;
  videoReceiver = null;
  ui.receiverStats.textContent = "—";
  ui.video.srcObject = null;
  ui.placeholder.hidden = false;
  ui.placeholder.firstElementChild.textContent = t("placeholder_wait");
  $("session-id").textContent = "—";
  $("disconnect").disabled = true;
  $("connect").disabled = false;
  setStatus(t("status_disconnected"));
}

function disconnect() {
  closeSession(true);
  socket?.close();
  socket = null;
  log(currentLang === "ko" ? "연결 해제" : "Disconnected");
}

async function connect() {
  saveSettings();
  const token = ui.token.value.trim();
  if (!token) {
    setStatus(t("status_need_token"), "error");
    log(currentLang === "ko" ? "시그널링 토큰을 입력하세요." : "Enter signaling token.");
    return;
  }

  closeSession(false);
  setStatus(t("status_connecting"));
  $("connect").disabled = true;

  socket = new WebSocket(signalingUrl());

  socket.onopen = () => {
    log(currentLang === "ko" ? "시그널링 연결 성공" : "Signaling connected");
    socket.send(JSON.stringify({ type: "session-create" }));
  };

  socket.onerror = () => {
    setStatus(t("status_failed"), "error");
    log(currentLang === "ko" ? "시그널링 WebSocket 오류" : "Signaling WebSocket error");
  };

  socket.onclose = () => {
    if (peer || sessionId) closeSession(false);
  };

  socket.onmessage = async (event) => {
    let message;
    try {
      message = JSON.parse(event.data);
    } catch (error) {
      log(`Invalid signaling JSON: ${error.message}`);
      return;
    }

    if (message.type === "error") {
      setStatus(t("status_error"), "error");
      log(message.message);
      return;
    }

    if (message.type === "session-create") {
      sessionId = message.session_id;
      $("session-id").textContent = sessionId;
      $("disconnect").disabled = false;
      await createOffer();
      return;
    }

    if (message.type === "answer") {
      try {
        await peer.setRemoteDescription({ type: "answer", sdp: message.sdp });
        log("WebRTC SDP answer applied");
      } catch (error) {
        log(`Answer failed: ${error.message}`);
      }
    }
  };
}

function configureJitterBuffer(receiver) {
  const targetMs = Number(ui.jitterBufferTarget.value);
  if ("playoutDelayHint" in receiver) {
    try {
      receiver.playoutDelayHint = targetMs / 1000;
    } catch (_) {
    }
  }
  if (!("jitterBufferTarget" in receiver)) return;
  try {
    receiver.jitterBufferTarget = targetMs;
    log(`jitterBufferTarget = ${targetMs} ms`);
  } catch (error) {
    log(`jitterBufferTarget failed: ${error.message}`);
  }
}

function averageDelayMs(totalDelaySeconds, emittedCount) {
  if (!Number.isFinite(totalDelaySeconds) || !emittedCount) return "—";
  return `${(totalDelaySeconds / emittedCount * 1000).toFixed(0)} ms`;
}

function intervalAverageDelayMs(totalDelaySeconds, emittedCount, previousDelay, previousCount, digits = 0) {
  if (
    !Number.isFinite(totalDelaySeconds) ||
    !Number.isFinite(emittedCount) ||
    !Number.isFinite(previousDelay) ||
    !Number.isFinite(previousCount)
  ) return "—";
  const intervalFrames = emittedCount - previousCount;
  if (intervalFrames <= 0) return "—";
  return `${((totalDelaySeconds - previousDelay) / intervalFrames * 1000).toFixed(digits)} ms`;
}

function intervalMbps(bytesReceived, timestamp, previousBytes, previousTimestamp) {
  if (
    !Number.isFinite(bytesReceived) ||
    !Number.isFinite(timestamp) ||
    !Number.isFinite(previousBytes) ||
    !Number.isFinite(previousTimestamp)
  ) return "—";
  const elapsedMs = timestamp - previousTimestamp;
  const receivedBytes = bytesReceived - previousBytes;
  if (elapsedMs <= 0 || receivedBytes < 0) return "—";
  return `${(receivedBytes * 8 / (elapsedMs * 1000)).toFixed(2)} Mbps`;
}

function startReceiverStats() {
  clearInterval(receiverStatsInterval);
  const activePeer = peer;
  let previousStats = null;

  const update = async () => {
    if (!activePeer || peer !== activePeer || activePeer.connectionState === "closed") return;
    try {
      const report = await activePeer.getStats();
      if (peer !== activePeer) return;

      let inboundVideo = null;
      let selectedPairId = null;
      let activeCandidatePair = null;
      const candidatePairs = new Map();
      report.forEach((stat) => {
        if (stat.type === "inbound-rtp" && (stat.kind === "video" || stat.mediaType === "video")) {
          inboundVideo = stat;
        } else if (stat.type === "transport" && stat.selectedCandidatePairId) {
          selectedPairId = stat.selectedCandidatePairId;
        } else if (stat.type === "candidate-pair") {
          candidatePairs.set(stat.id, stat);
          if (!activeCandidatePair && stat.nominated && stat.state === "succeeded") {
            activeCandidatePair = stat;
          }
        }
      });
      if (selectedPairId && candidatePairs.has(selectedPairId)) {
        activeCandidatePair = candidatePairs.get(selectedPairId);
      }

      if (!inboundVideo) {
        ui.receiverStats.textContent = "—";
        return;
      }

      const emitted = inboundVideo.jitterBufferEmittedCount;
      const currentStats = {
        emitted,
        jitterBufferDelay: inboundVideo.jitterBufferDelay,
        jitterBufferTargetDelay: inboundVideo.jitterBufferTargetDelay,
        jitterBufferMinimumDelay: inboundVideo.jitterBufferMinimumDelay,
        totalDecodeTime: inboundVideo.totalDecodeTime,
        framesDecoded: inboundVideo.framesDecoded,
        framesDropped: inboundVideo.framesDropped,
        bytesReceived: inboundVideo.bytesReceived,
        timestamp: inboundVideo.timestamp,
      };
      const fps = Number.isFinite(inboundVideo.framesPerSecond) ? inboundVideo.framesPerSecond.toFixed(1) : "—";
      const rttSeconds = activeCandidatePair?.currentRoundTripTime;
      const ping = Number.isFinite(rttSeconds) ? `${(rttSeconds * 500).toFixed(1)} ms` : "—";
      const decodeMs = intervalAverageDelayMs(
        currentStats.totalDecodeTime,
        currentStats.framesDecoded,
        previousStats?.totalDecodeTime,
        previousStats?.framesDecoded,
        1
      );
      const decoderImpl = inboundVideo.decoderImplementation || "—";
      const jitter = Number.isFinite(inboundVideo.jitter) ? `${(inboundVideo.jitter * 1000).toFixed(0)} ms` : "—";
      ui.receiverStats.textContent = [
        `${fps} FPS`,
        `Ping ${ping}`,
        `Decode ${decodeMs} (${decoderImpl})`,
        `JB 1s ${intervalAverageDelayMs(currentStats.jitterBufferDelay, emitted, previousStats?.jitterBufferDelay, previousStats?.emitted)}`,
        `Target ${intervalAverageDelayMs(currentStats.jitterBufferTargetDelay, emitted, previousStats?.jitterBufferTargetDelay, previousStats?.emitted)}`,
        `Min ${intervalAverageDelayMs(currentStats.jitterBufferMinimumDelay, emitted, previousStats?.jitterBufferMinimumDelay, previousStats?.emitted)}`,
        `Jitter ${jitter}`,
        `${intervalMbps(currentStats.bytesReceived, currentStats.timestamp, previousStats?.bytesReceived, previousStats?.timestamp)}`,
        `Lost ${inboundVideo.packetsLost ?? "—"}`,
        `Decoded ${inboundVideo.framesDecoded ?? "—"}`,
        `Dropped ${inboundVideo.framesDropped ?? "—"}`,
        `Freeze ${inboundVideo.freezeCount ?? "—"}`,
      ].join(" · ");
      previousStats = currentStats;
    } catch (error) {
      if (peer !== activePeer) return;
      clearInterval(receiverStatsInterval);
      receiverStatsInterval = null;
    }
  };

  void update();
  receiverStatsInterval = setInterval(update, 1000);
}

async function createOffer() {
  peer = new RTCPeerConnection(rtcConfiguration());

  peer.ontrack = (event) => {
    videoReceiver = event.receiver;
    configureJitterBuffer(videoReceiver);
    startReceiverStats();
    ui.video.srcObject = event.streams[0] || new MediaStream(event.track ? [event.track] : []);
    ui.placeholder.hidden = false;
    ui.placeholder.firstElementChild.textContent = t("placeholder_frames");
    clearTimeout(videoFrameTimeout);
    videoFrameTimeout = setTimeout(() => {
      if (ui.video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA) {
        log(currentLang === "ko" ? "영상 프레임을 받지 못했습니다." : "Timed out waiting for video frames.");
      }
    }, 5000);
  };

  ui.video.onloadeddata = () => {
    clearTimeout(videoFrameTimeout);
    videoFrameTimeout = null;
    ui.placeholder.hidden = true;
    log(currentLang === "ko" ? "첫 영상 프레임 수신" : "First video frame received");
  };

  peer.onicecandidate = (event) => {
    if (!event.candidate) return;
    const candidate = event.candidate.toJSON();
    if (!sessionId) {
      pendingCandidates.push(candidate);
      return;
    }
    socket?.send(JSON.stringify({
      type: "ice-candidate",
      session_id: sessionId,
      candidate: candidate.candidate,
      sdp_mid: candidate.sdpMid,
      sdp_mline_index: candidate.sdpMLineIndex,
    }));
  };

  peer.onconnectionstatechange = () => {
    const state = peer.connectionState;
    log(`WebRTC: ${state}`);
    if (state === "connected") setStatus(t("status_connected"), "connected");
    if (state === "failed" || state === "disconnected") setStatus(state, "error");
  };

  peer.addTransceiver("video", { direction: "recvonly" });
  const offer = await peer.createOffer();
  await peer.setLocalDescription(offer);

  socket.send(JSON.stringify({
    type: "offer",
    session_id: sessionId,
    sdp: peer.localDescription.sdp,
  }));
}

function fullscreenElement() {
  return document.fullscreenElement || document.webkitFullscreenElement || null;
}

async function toggleFullscreen() {
  try {
    if (fullscreenElement()) {
      if (document.exitFullscreen) await document.exitFullscreen();
      else if (document.webkitExitFullscreen) await document.webkitExitFullscreen();
      return;
    }
    if (ui.viewer.requestFullscreen) await ui.viewer.requestFullscreen();
    else if (ui.viewer.webkitRequestFullscreen) await ui.viewer.webkitRequestFullscreen();
  } catch (error) {
    log(`Fullscreen failed: ${error.message}`);
  }
}

function updateFullscreenButton() {
  const active = Boolean(fullscreenElement());
  ui.fullscreen.textContent = active ? t("btn_fullscreen_exit") : t("btn_fullscreen");
}

$("theme-dark").onclick = () => applyTheme("dark");
$("theme-light").onclick = () => applyTheme("light");
$("lang-ko").onclick = () => applyLang("ko");
$("lang-en").onclick = () => applyLang("en");
$("clear-log").onclick = () => { ui.log.textContent = ""; };

$("check-server").onclick = checkServer;
$("connect").onclick = connect;
$("disconnect").onclick = disconnect;
$("create-display").onclick = createDisplay;
$("start-stream").onclick = () => controlStream("start");
$("stop-stream").onclick = () => controlStream("stop");
ui.jitterBufferTarget.onchange = () => {
  if (videoReceiver) configureJitterBuffer(videoReceiver);
};
ui.fullscreen.onclick = toggleFullscreen;
ui.video.ondblclick = toggleFullscreen;
document.addEventListener("fullscreenchange", updateFullscreenButton);
document.addEventListener("webkitfullscreenchange", updateFullscreenButton);

applyTheme(currentTheme);
applyLang(currentLang);
checkServer();
