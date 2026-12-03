const $ = (id) => document.getElementById(id);

let socket = null;
let peer = null;
let sessionId = null;
let pendingCandidates = [];
let videoFrameTimeout = null;

const ui = {
  serverUrl: $("server-url"),
  token: $("token"),
  iceServers: $("ice-servers"),
  status: $("connection-status"),
  viewer: document.querySelector(".viewer"),
  fullscreen: $("fullscreen"),
  video: $("video"),
  placeholder: $("video-placeholder"),
  log: $("log"),
};

ui.serverUrl.value = localStorage.getItem("slimedisplay-server-url") || ui.serverUrl.value;
ui.token.value = localStorage.getItem("slimedisplay-test-token") || "";

function saveSettings() {
  localStorage.setItem("slimedisplay-server-url", ui.serverUrl.value.trim());
  localStorage.setItem("slimedisplay-test-token", ui.token.value.trim());
}

function normalizeServerUrl() {
  const value = ui.serverUrl.value.trim();
  if (!value) throw new Error("서버 주소를 입력하세요.");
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
    if (!token) throw new Error("관리 토큰을 입력하세요.");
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
  setStatus("확인 중");
  try {
    await api("/api/health");
    const device = await api("/api/device");
    $("device-name").textContent = device.name;
    $("server-id").textContent = device.server_id;
    $("protocol-version").textContent = device.protocol_version;
    $("library-version").textContent = device.library_version ?? "알 수 없음";
    setStatus("서버 응답");
    await refreshDisplay();
    log("서버 연결 확인 완료");
  } catch (error) {
    setStatus("연결 실패", "error");
    log(`서버 확인 실패: ${error.message}`);
  }
}

async function refreshDisplay() {
  try {
    const status = await api("/api/display");
    let detail = status.state;
    if (status.info) {
      detail += ` · ${status.info.width}x${status.info.height} · ${status.info.refresh_rate}Hz`;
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
    $("display-status").textContent = `DisplayReady · ${display.width}x${display.height} · ${display.refresh_rate}Hz`;
    log("가상 디스플레이 생성 완료");
  } catch (error) {
    log(`디스플레이 생성 실패: ${error.message}`);
  }
}

async function controlStream(action) {
  try {
    await api(`/api/stream/${action}`, { method: "POST", auth: true });
    log(`스트림 ${action === "start" ? "시작" : "정지"} 완료`);
    await refreshDisplay();
  } catch (error) {
    log(`스트림 ${action} 실패: ${error.message}`);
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
  ui.video.srcObject = null;
  ui.placeholder.hidden = false;
  ui.placeholder.firstElementChild.textContent = "서버에 연결하면 영상을 표시합니다.";
  $("session-id").textContent = "세션 없음";
  $("disconnect").disabled = true;
  $("connect").disabled = false;
  setStatus("미연결");
}

function disconnect() {
  closeSession(true);
  socket?.close();
  socket = null;
  log("연결 해제");
}

async function connect() {
  saveSettings();
  const token = ui.token.value.trim();
  if (!token) {
    setStatus("토큰 필요", "error");
    log("시그널링 토큰을 입력하세요.");
    return;
  }

  closeSession(false);
  setStatus("연결 중");
  $("connect").disabled = true;

  socket = new WebSocket(signalingUrl());

  socket.onopen = () => {
    log("시그널링 연결 성공");
    socket.send(JSON.stringify({ type: "session-create" }));
  };

  socket.onerror = () => {
    setStatus("연결 실패", "error");
    log("시그널링 WebSocket 오류");
  };

  socket.onclose = () => {
    if (peer || sessionId) closeSession(false);
  };

  socket.onmessage = async (event) => {
    let message;
    try {
      message = JSON.parse(event.data);
    } catch (error) {
      log(`잘못된 시그널링 응답: ${error.message}`);
      return;
    }

    if (message.type === "error") {
      setStatus("오류", "error");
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
        log("WebRTC SDP answer 적용 완료");
      } catch (error) {
        log(`Answer 적용 실패: ${error.message}`);
      }
    }
  };
}

async function createOffer() {
  peer = new RTCPeerConnection(rtcConfiguration());

  peer.ontrack = (event) => {
    ui.video.srcObject = event.streams[0] || new MediaStream(event.track ? [event.track] : []);
    ui.placeholder.hidden = false;
    ui.placeholder.firstElementChild.textContent = "영상 프레임을 기다리는 중…";
    clearTimeout(videoFrameTimeout);
    videoFrameTimeout = setTimeout(() => {
      if (ui.video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA) {
        ui.placeholder.firstElementChild.textContent =
          "영상 프레임이 없습니다. 서버의 화면 기록 권한과 스트림 상태를 확인하세요.";
        log("영상 트랙은 연결됐지만 프레임을 받지 못했습니다.");
      }
    }, 5000);
  };

  ui.video.onloadeddata = () => {
    clearTimeout(videoFrameTimeout);
    videoFrameTimeout = null;
    ui.placeholder.hidden = true;
    log("첫 영상 프레임 수신");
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
    log(`WebRTC 상태: ${state}`);
    if (state === "connected") setStatus("연결됨", "connected");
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

$("check-server").onclick = checkServer;
$("connect").onclick = connect;
$("disconnect").onclick = disconnect;
$("create-display").onclick = createDisplay;
$("start-stream").onclick = () => controlStream("start");
$("stop-stream").onclick = () => controlStream("stop");

function fullscreenElement() {
  return document.fullscreenElement || document.webkitFullscreenElement || null;
}

async function toggleFullscreen() {
  try {
    if (fullscreenElement()) {
      if (document.exitFullscreen) {
        await document.exitFullscreen();
      } else if (document.webkitExitFullscreen) {
        document.webkitExitFullscreen();
      }
      return;
    }

    if (ui.viewer.requestFullscreen) {
      await ui.viewer.requestFullscreen();
    } else if (ui.viewer.webkitRequestFullscreen) {
      ui.viewer.webkitRequestFullscreen();
    } else {
      throw new Error("이 브라우저는 전체 화면을 지원하지 않습니다.");
    }
  } catch (error) {
    log(`전체 화면 전환 실패: ${error.message}`);
  }
}

function updateFullscreenButton() {
  const active = Boolean(fullscreenElement());
  ui.fullscreen.textContent = active ? "전체 화면 종료" : "전체 화면";
  ui.fullscreen.setAttribute(
    "aria-label",
    active ? "전체 화면 종료" : "전체 화면으로 보기",
  );
}

ui.fullscreen.onclick = toggleFullscreen;
ui.video.ondblclick = toggleFullscreen;
document.addEventListener("fullscreenchange", updateFullscreenButton);
document.addEventListener("webkitfullscreenchange", updateFullscreenButton);

checkServer();
