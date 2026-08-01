use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::time::Instant;

use super::{MediaTime, Pt, SeqNo, Ssrc};

const MAX_OBSERVATION_CAPACITY: usize = 16_384;

/// The source of an RTP send-enqueue observation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RtpSendEnqueueKind {
    /// An original media packet created by the frame-level packetizer.
    Primary,
}

/// Payload-free metadata captured when a frame-level RTP packet enters the send queue.
///
/// Retransmissions, padding, and packets written through the direct RTP API do not produce
/// observations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RtpSendEnqueueObservation {
    kind: RtpSendEnqueueKind,
    payload_type: Pt,
    ssrc: Ssrc,
    media_time: MediaTime,
    rtp_timestamp: u32,
    sequence_number: SeqNo,
    marker: bool,
    enqueued_at: Instant,
}

impl RtpSendEnqueueObservation {
    pub(crate) fn primary(
        payload_type: Pt,
        ssrc: Ssrc,
        media_time: MediaTime,
        rtp_timestamp: u32,
        sequence_number: SeqNo,
        marker: bool,
        enqueued_at: Instant,
    ) -> Self {
        Self {
            kind: RtpSendEnqueueKind::Primary,
            payload_type,
            ssrc,
            media_time,
            rtp_timestamp,
            sequence_number,
            marker,
            enqueued_at,
        }
    }

    /// The source of this observation.
    pub fn kind(&self) -> RtpSendEnqueueKind {
        self.kind
    }

    /// The negotiated primary payload type.
    pub fn payload_type(&self) -> Pt {
        self.payload_type
    }

    /// The primary media SSRC.
    pub fn ssrc(&self) -> Ssrc {
        self.ssrc
    }

    /// The full media-time identity before RTP timestamp truncation.
    pub fn media_time(&self) -> MediaTime {
        self.media_time
    }

    /// The low 32 bits written to the RTP header timestamp.
    pub fn rtp_timestamp(&self) -> u32 {
        self.rtp_timestamp
    }

    /// The extended primary RTP sequence number assigned at packet creation.
    pub fn sequence_number(&self) -> SeqNo {
        self.sequence_number
    }

    /// Whether this packet marks a frame boundary.
    pub fn marker(&self) -> bool {
        self.marker
    }

    /// The monotonic time supplied to str0m when the packet entered the send queue.
    pub fn enqueued_at(&self) -> Instant {
        self.enqueued_at
    }
}

pub(crate) struct RtpSendEnqueueObserver {
    capacity: NonZeroUsize,
    observations: VecDeque<RtpSendEnqueueObservation>,
    overflow_count: u64,
}

impl RtpSendEnqueueObserver {
    pub(crate) fn new(capacity: NonZeroUsize) -> Self {
        let capacity = NonZeroUsize::new(capacity.get().min(MAX_OBSERVATION_CAPACITY))
            .unwrap_or(NonZeroUsize::MIN);
        Self {
            capacity,
            observations: VecDeque::new(),
            overflow_count: 0,
        }
    }

    pub(crate) fn observe(&mut self, observation: RtpSendEnqueueObservation) {
        if self.observations.len() == self.capacity.get() {
            self.observations.pop_front();
            self.overflow_count = self.overflow_count.saturating_add(1);
        }
        self.observations.push_back(observation);
    }

    pub(crate) fn poll(&mut self) -> Option<RtpSendEnqueueObservation> {
        self.observations.pop_front()
    }

    pub(crate) fn overflow_count(&self) -> u64 {
        self.overflow_count
    }
}

#[cfg(test)]
mod tests {
    use super::RtpSendEnqueueObserver;
    use std::num::NonZeroUsize;

    #[test]
    fn extreme_requested_capacity_is_lazily_bounded() {
        let observer = RtpSendEnqueueObserver::new(NonZeroUsize::MAX);

        assert_eq!(observer.capacity.get(), 16_384);
        assert_eq!(observer.observations.capacity(), 0);
    }
}
