use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Weak,
    },
    time::{Duration, Instant, SystemTime},
};

use ::webrtc::{
    api::{
        interceptor_registry::register_default_interceptors,
        media_engine::{MediaEngine, MIME_TYPE_H264},
        APIBuilder,
    },
    ice_transport::{ice_candidate::RTCIceCandidateInit, ice_server::RTCIceServer},
    interceptor::registry::Registry,
    media::Sample,
    peer_connection::{
        configuration::RTCConfiguration, peer_connection_state::RTCPeerConnectionState,
        sdp::session_description::RTCSessionDescription, RTCPeerConnection,
    },
    rtp_transceiver::{
        rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType},
        RTCPFeedback,
    },
    track::track_local::{track_local_static_sample::TrackLocalStaticSample, TrackLocal},
};
use serde::Serialize;
use thiserror::Error;
use tokio::{
    sync::{Notify, RwLock},
    task::JoinHandle,
    time::timeout,
};
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::streaming::{FrameSubscriber, StreamManager};

const H264_PAYLOAD_TYPE: u8 = 102;
/// Constrained Baseline, which every browser offers.
// TODO: the level (3.1) is too low for 1080p60 on some clients (issue.md #1).
const H264_FMTP: &str = "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e02a";
const ICE_GATHERING_TIMEOUT: Duration = Duration::from_secs(3);
const DEFAULT_FRAME_DURATION: Duration = Duration::from_micros(16_667);
const VIDEO_CLOCK_RATE: u32 = 90_000;

#[derive(Debug, Error)]
pub enum PeerError {
    #[error("unknown session `{0}`")]
    UnknownSession(String),
    #[error("server is shutting down")]
    ShuttingDown,
    #[error("session `{0}` has already received an offer")]
    AlreadyNegotiated(String),
    #[error("webrtc error: {0}")]
    Webrtc(#[from] ::webrtc::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PeerState {
    New,
    Negotiating,
    Connected,
    Closed,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    pub session_id: String,
    pub state: PeerState,
}

struct PeerSession {
    state: PeerState,
    connection: Option<Arc<RTCPeerConnection>>,
    /// Task forwarding frames from a `FrameSubscriber` to the video track.
    frame_task: Option<JoinHandle<()>>,
}

type Sessions = RwLock<HashMap<String, PeerSession>>;

/// Manages independent WebRTC peer connections, one per streaming session.
pub struct PeerConnectionManager {
    streams: Arc<StreamManager>,
    ice_servers: Vec<String>,
    sessions: Arc<Sessions>,
    shutting_down: AtomicBool,
}

impl PeerConnectionManager {
    pub fn new(streams: Arc<StreamManager>, ice_servers: Vec<String>) -> Self {
        Self {
            streams,
            ice_servers,
            sessions: Arc::default(),
            shutting_down: AtomicBool::new(false),
        }
    }

    pub async fn create_session(&self) -> Result<String, PeerError> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err(PeerError::ShuttingDown);
        }

        let session_id = Uuid::new_v4().to_string();
        self.sessions.write().await.insert(
            session_id.clone(),
            PeerSession {
                state: PeerState::New,
                connection: None,
                frame_task: None,
            },
        );
        info!(%session_id, "session created");
        Ok(session_id)
    }

    /// Applies the client's SDP offer and returns the server's SDP answer.
    ///
    /// The answer already contains the server's ICE candidates (no trickle from
    /// the server), so signaling stays request/reply.
    pub async fn handle_offer(&self, session_id: &str, sdp: &str) -> Result<String, PeerError> {
        {
            let mut sessions = self.sessions.write().await;
            let session = sessions
                .get_mut(session_id)
                .ok_or_else(|| PeerError::UnknownSession(session_id.to_owned()))?;
            if session.state != PeerState::New {
                return Err(PeerError::AlreadyNegotiated(session_id.to_owned()));
            }
            session.state = PeerState::Negotiating;
        }

        // The lock is released here: negotiation must not block other sessions.
        let connection = self.new_connection().await?;
        let (answer, frame_task) = match self.negotiate(session_id, &connection, sdp).await {
            Ok(result) => result,
            Err(e) => {
                let _ = connection.close().await;
                return Err(e);
            }
        };

        let mut sessions = self.sessions.write().await;
        let Some(session) = sessions.get_mut(session_id) else {
            // Closed while we were negotiating.
            drop(sessions);
            frame_task.abort();
            let _ = connection.close().await;
            return Err(PeerError::UnknownSession(session_id.to_owned()));
        };
        session.connection = Some(connection);
        session.frame_task = Some(frame_task);
        Ok(answer)
    }

    async fn new_connection(&self) -> Result<Arc<RTCPeerConnection>, PeerError> {
        let mut media = MediaEngine::default();
        media.register_codec(
            RTCRtpCodecParameters {
                capability: h264_capability(),
                payload_type: H264_PAYLOAD_TYPE,
                ..Default::default()
            },
            RTPCodecType::Video,
        )?;
        let interceptors = register_default_interceptors(Registry::new(), &mut media)?;
        let api = APIBuilder::new()
            .with_media_engine(media)
            .with_interceptor_registry(interceptors)
            .build();

        let mut config = RTCConfiguration::default();
        if !self.ice_servers.is_empty() {
            config.ice_servers = vec![RTCIceServer {
                urls: self.ice_servers.clone(),
                ..Default::default()
            }];
        }
        Ok(Arc::new(api.new_peer_connection(config).await?))
    }

    async fn negotiate(
        &self,
        session_id: &str,
        connection: &Arc<RTCPeerConnection>,
        sdp: &str,
    ) -> Result<(String, JoinHandle<()>), PeerError> {
        let track = Arc::new(TrackLocalStaticSample::new(
            h264_capability(),
            "video".to_owned(),
            "slimedisplay".to_owned(),
        ));
        let sender = connection
            .add_track(track.clone() as Arc<dyn TrackLocal + Send + Sync>)
            .await?;
        // RTCP must be read for the interceptors (NACK, reports) to work.
        tokio::spawn(async move {
            let mut buffer = vec![0u8; 1500];
            while sender.read(&mut buffer).await.is_ok() {}
        });

        let connected = Arc::new(Notify::new());
        watch_state(
            connection,
            Arc::downgrade(&self.sessions),
            session_id.to_owned(),
            connected.clone(),
        );

        connection
            .set_remote_description(RTCSessionDescription::offer(sdp.to_owned())?)
            .await?;
        let answer = connection.create_answer(None).await?;
        let mut gathered = connection.gathering_complete_promise().await;
        connection.set_local_description(answer).await?;
        if timeout(ICE_GATHERING_TIMEOUT, gathered.recv()).await.is_err() {
            warn!(%session_id, "ICE gathering timed out; answering with partial candidates");
        }
        let answer = connection
            .local_description()
            .await
            .ok_or_else(|| ::webrtc::Error::new("no local description".to_owned()))?;

        let streams = self.streams.clone();
        let frame_task = tokio::spawn(async move {
            // Samples written before the connection is up are discarded, which
            // would lose the first keyframe, so subscribe only once connected.
            connected.notified().await;
            forward_frames(streams.subscribe(), track).await;
        });

        Ok((answer.sdp, frame_task))
    }

    pub async fn add_ice_candidate(
        &self,
        session_id: &str,
        candidate: &str,
        sdp_mid: Option<&str>,
        sdp_mline_index: Option<u16>,
    ) -> Result<(), PeerError> {
        let connection = self
            .sessions
            .read()
            .await
            .get(session_id)
            .ok_or_else(|| PeerError::UnknownSession(session_id.to_owned()))?
            .connection
            .clone();

        // An empty candidate marks the end of the client's candidates.
        if candidate.is_empty() {
            return Ok(());
        }
        let Some(connection) = connection else {
            debug!(%session_id, "ignoring ICE candidate received before the offer");
            return Ok(());
        };
        connection
            .add_ice_candidate(RTCIceCandidateInit {
                candidate: candidate.to_owned(),
                sdp_mid: sdp_mid.map(str::to_owned),
                sdp_mline_index,
                username_fragment: None,
            })
            .await?;
        Ok(())
    }

    pub async fn close_session(&self, session_id: &str) -> Result<(), PeerError> {
        let session = self
            .sessions
            .write()
            .await
            .remove(session_id)
            .ok_or_else(|| PeerError::UnknownSession(session_id.to_owned()))?;

        if let Some(task) = session.frame_task {
            task.abort();
        }
        if let Some(connection) = session.connection {
            if let Err(e) = connection.close().await {
                warn!(%session_id, error = %e, "failed to close peer connection");
            }
        }
        info!(%session_id, "session closed");
        Ok(())
    }

    /// Rejects new sessions from now on.
    pub fn begin_shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
    }

    pub async fn close_all(&self) {
        let ids: Vec<String> = self.sessions.read().await.keys().cloned().collect();
        for id in ids {
            let _ = self.close_session(&id).await;
        }
    }

    pub async fn list_sessions(&self) -> Vec<SessionSummary> {
        self.sessions
            .read()
            .await
            .iter()
            .map(|(id, session)| SessionSummary {
                session_id: id.clone(),
                state: session.state,
            })
            .collect()
    }
}

fn h264_capability() -> RTCRtpCodecCapability {
    RTCRtpCodecCapability {
        mime_type: MIME_TYPE_H264.to_owned(),
        clock_rate: VIDEO_CLOCK_RATE,
        channels: 0,
        sdp_fmtp_line: H264_FMTP.to_owned(),
        rtcp_feedback: vec![RTCPFeedback {
            typ: "nack".to_owned(),
            parameter: String::new(),
        }],
    }
}

/// Mirrors the connection state into the session and stops sending when it dies.
fn watch_state(
    connection: &RTCPeerConnection,
    sessions: Weak<Sessions>,
    session_id: String,
    connected: Arc<Notify>,
) {
    connection.on_peer_connection_state_change(Box::new(move |state| {
        let sessions = sessions.clone();
        let session_id = session_id.clone();
        let connected = connected.clone();
        Box::pin(async move {
            info!(%session_id, %state, "peer connection state changed");
            let new_state = match state {
                RTCPeerConnectionState::Connected => {
                    // Stores a permit if the frame task is not waiting yet.
                    connected.notify_one();
                    PeerState::Connected
                }
                RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed => {
                    PeerState::Closed
                }
                _ => return,
            };
            let Some(sessions) = sessions.upgrade() else {
                return;
            };
            if let Some(session) = sessions.write().await.get_mut(&session_id) {
                session.state = new_state;
                if new_state == PeerState::Closed {
                    if let Some(task) = session.frame_task.take() {
                        task.abort();
                    }
                }
            };
        })
    }));
}

/// Writes Annex-B H.264 access units from the native encoder to the track.
async fn forward_frames(mut frames: FrameSubscriber, track: Arc<TrackLocalStaticSample>) {
    let mut previous_pts: Option<i64> = None;
    let mut previous_callback: Option<Instant> = None;
    while let Some(frame) = frames.recv().await {
        let now = Instant::now();
        let callback_to_send = now.duration_since(frame.callback_received_at);
        let callback_interval =
            previous_callback.map(|at| frame.callback_received_at.saturating_duration_since(at));
        previous_callback = Some(frame.callback_received_at);
        let encoded_frame_bytes = frame.data.len();
        // Not capped: after an idle screen the RTP clock must advance by the
        // whole pause, or later frames look late to the receiver.
        let gap = previous_pts.map(|previous| {
            duration_from_pts(frame.pts, previous).unwrap_or(DEFAULT_FRAME_DURATION)
        });
        previous_pts = Some(frame.pts);

        let send_started_at = SystemTime::now();
        let send_started_unix_ms =
            send_started_at.duration_since(SystemTime::UNIX_EPOCH);
        let write_started = Instant::now();
        // `write_sample` stamps a packet first and advances the timestamp by
        // `duration` afterwards. An empty sample emits no packets, so it moves
        // the clock to this frame's time before the frame is sent.
        if let Some(gap) = gap {
            let advance = Sample {
                duration: gap,
                ..Default::default()
            };
            if let Err(e) = track.write_sample(&advance).await {
                warn!(error = %e, "failed to advance the RTP timestamp");
            }
        }
        let sample = Sample {
            data: frame.data,
            duration: Duration::ZERO,
            ..Default::default()
        };
        let result = track.write_sample(&sample).await;
        let write_duration = write_started.elapsed();
        let send_completed_at = SystemTime::now();
        let send_completed_unix_ms =
            send_completed_at.duration_since(SystemTime::UNIX_EPOCH);
        debug!(
            capture_timestamp_100ns = frame.pts,
            send_started_unix_ms = ?send_started_unix_ms
                .map(|timestamp| timestamp.as_secs_f64() * 1000.0),
            send_completed_unix_ms = ?send_completed_unix_ms
                .map(|timestamp| timestamp.as_secs_f64() * 1000.0),
            callback_to_send_ms = callback_to_send.as_secs_f64() * 1000.0,
            callback_interval_ms = callback_interval
                .map(|interval| interval.as_secs_f64() * 1000.0),
            track_write_ms = write_duration.as_secs_f64() * 1000.0,
            encoded_frame_bytes,
            ingest_queue_depth = frame.ingest_queue_depth,
            ingest_queue_drops = frame.ingest_queue_drops,
            is_keyframe = frame.is_keyframe,
            "WebRTC frame forwarding metrics"
        );
        if let Err(e) = result {
            warn!(
                capture_timestamp_100ns = frame.pts,
                error = %e,
                "failed to send video sample"
            );
        }
    }
}

/// Time between two presentation timestamps (100 ns units), or `None` if they
/// do not increase.
///
/// The result is a whole number of RTP ticks, derived from the absolute
/// timestamps so that rounding errors do not accumulate.
fn duration_from_pts(current: i64, previous: i64) -> Option<Duration> {
    if current <= previous {
        return None;
    }
    let rtp_ticks =
        |pts: i64| (i128::from(pts) * i128::from(VIDEO_CLOCK_RATE) + 5_000_000) / 10_000_000;
    let ticks = u32::try_from(rtp_ticks(current) - rtp_ticks(previous)).ok()?;
    // The library truncates `seconds * clock_rate`; the half tick keeps it exact.
    Some(Duration::from_secs_f64(
        (f64::from(ticks) + 0.5) / f64::from(VIDEO_CLOCK_RATE),
    ))
}

#[cfg(test)]
mod tests {
    use super::{duration_from_pts, VIDEO_CLOCK_RATE};
    use std::time::Duration;

    fn samples(duration: Duration) -> u32 {
        (duration.as_secs_f64() * f64::from(VIDEO_CLOCK_RATE)) as u32
    }

    #[test]
    fn converts_100ns_pts_deltas_to_rtp_ticks() {
        assert_eq!(samples(duration_from_pts(166_667, 0).unwrap()), 1500);
        assert_eq!(samples(duration_from_pts(50_000_000, 0).unwrap()), 450_000);
    }

    #[test]
    fn rounding_does_not_accumulate() {
        let pts = |frame: i64| frame * 10_000_000 / 60;
        let total: u32 = (1..=3600)
            .map(|frame| samples(duration_from_pts(pts(frame), pts(frame - 1)).unwrap()))
            .sum();
        assert_eq!(total, 60 * VIDEO_CLOCK_RATE);
    }

    #[test]
    fn rejects_non_increasing_pts() {
        assert_eq!(duration_from_pts(10, 10), None);
        assert_eq!(duration_from_pts(9, 10), None);
    }
}
