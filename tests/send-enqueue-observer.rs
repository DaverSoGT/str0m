use std::net::Ipv4Addr;
use std::num::NonZeroUsize;

use str0m::media::{Direction, MediaKind, MediaTime, Mid, Pt};
use str0m::rtp::{RtpSendEnqueueKind, RtpSendEnqueueObservation};
use str0m::{Event, Rtc, RtcError};

mod common;
use common::{Peer, TestRtc, init_crypto_default, negotiate, progress};

fn connected_h264_pair(capacity: Option<usize>) -> (TestRtc, TestRtc, Mid, Pt) {
    init_crypto_default();

    let mut config = Rtc::builder();
    if let Some(capacity) = capacity {
        config = config.set_rtp_send_enqueue_observation_capacity(
            NonZeroUsize::new(capacity).expect("test capacity must be non-zero"),
        );
    }

    let mut sender =
        TestRtc::new_with_rtc(Peer::Left.span(), config.build(std::time::Instant::now()));
    let mut receiver = TestRtc::new(Peer::Right);
    sender.add_host_candidate((Ipv4Addr::new(1, 1, 1, 1), 1000).into());
    receiver.add_host_candidate((Ipv4Addr::new(2, 2, 2, 2), 2000).into());

    let mid = negotiate(&mut sender, &mut receiver, |change| {
        change.add_media(MediaKind::Video, Direction::SendOnly, None, None, None)
    });
    while !sender.is_connected() || !receiver.is_connected() {
        progress(&mut sender, &mut receiver).expect("peers must connect");
    }

    let pt = sender.params_h264().pt();
    (sender, receiver, mid, pt)
}

fn write_h264_frame(
    sender: &mut TestRtc,
    receiver: &mut TestRtc,
    mid: Mid,
    pt: Pt,
    media_time: MediaTime,
    payload: Vec<u8>,
) {
    let wallclock = sender.start + sender.duration();
    sender
        .writer(mid)
        .expect("video writer")
        .write(pt, wallclock, media_time, payload)
        .expect("frame write");
    progress(sender, receiver).expect("frame progress");
}

fn drain_observations(sender: &mut TestRtc) -> Vec<RtpSendEnqueueObservation> {
    std::iter::from_fn(|| sender.poll_rtp_send_enqueue_observation()).collect()
}

fn small_idr() -> Vec<u8> {
    vec![0, 0, 0, 1, 0x65, 0x88, 0x84]
}

#[test]
fn send_enqueue_observer_is_disabled_by_default_without_affecting_media() {
    let (mut sender, mut receiver, mid, pt) = connected_h264_pair(None);

    write_h264_frame(
        &mut sender,
        &mut receiver,
        mid,
        pt,
        MediaTime::from_90khz(90_000),
        small_idr(),
    );

    assert!(
        receiver
            .events
            .iter()
            .any(|(_, event)| matches!(event, Event::MediaData(_)))
    );
    assert!(sender.poll_rtp_send_enqueue_observation().is_none());
    assert_eq!(sender.rtp_send_enqueue_observation_overflow_count(), 0);
}

#[test]
fn send_enqueue_observer_reports_exact_payload_free_primary_metadata() {
    let (mut sender, mut receiver, mid, pt) = connected_h264_pair(Some(8));
    let full_time = MediaTime::from_90khz(u64::from(u32::MAX) + 7);
    let mut payload = small_idr();
    payload.extend_from_slice(b"PRIVATE_PAYLOAD_3177");

    write_h264_frame(
        &mut sender,
        &mut receiver,
        mid,
        pt,
        full_time,
        payload,
    );
    let observation = sender
        .poll_rtp_send_enqueue_observation()
        .expect("primary enqueue observation");

    assert_eq!(observation.kind(), RtpSendEnqueueKind::Primary);
    assert_eq!(observation.payload_type(), pt);
    assert_eq!(observation.media_time(), full_time);
    assert_eq!(observation.rtp_timestamp(), 6);
    assert!(observation.marker());
    assert!(observation.ssrc() != 0.into());
    assert!(observation.enqueued_at() >= sender.start);
    assert!(!format!("{observation:?}").contains("PRIVATE_PAYLOAD_3177"));
}

#[test]
fn fragmented_frame_observations_share_timestamp_and_mark_only_the_tail() {
    let (mut sender, mut receiver, mid, pt) = connected_h264_pair(Some(16));
    let full_time = MediaTime::from_90khz((1_u64 << 32) + 123);
    let mut payload = small_idr();
    payload.resize(4_000, 0x55);

    write_h264_frame(
        &mut sender,
        &mut receiver,
        mid,
        pt,
        full_time,
        payload,
    );
    let observations = drain_observations(&mut sender);

    assert!(observations.len() > 1);
    assert!(
        observations
            .iter()
            .all(|item| item.media_time() == full_time && item.rtp_timestamp() == 123)
    );
    assert_eq!(
        observations.iter().filter(|item| item.marker()).count(),
        1
    );
    assert!(observations.last().is_some_and(|item| item.marker()));
}

#[test]
fn bounded_observer_drops_oldest_and_reports_overflow() -> Result<(), RtcError> {
    let (mut sender, mut receiver, mid, pt) = connected_h264_pair(Some(2));

    for timestamp in 1..=3 {
        write_h264_frame(
            &mut sender,
            &mut receiver,
            mid,
            pt,
            MediaTime::from_90khz(timestamp),
            small_idr(),
        );
    }
    let observations = drain_observations(&mut sender);
    let retained_times: Vec<_> = observations
        .iter()
        .map(|item| item.media_time().numer())
        .collect();

    assert_eq!(retained_times, [2, 3]);
    assert_eq!(sender.rtp_send_enqueue_observation_overflow_count(), 1);
    Ok(())
}

#[test]
fn full_media_time_distinguishes_identical_wire_timestamp_generations() {
    let (mut sender, mut receiver, mid, pt) = connected_h264_pair(Some(4));

    for timestamp in [0, 1_u64 << 32] {
        write_h264_frame(
            &mut sender,
            &mut receiver,
            mid,
            pt,
            MediaTime::from_90khz(timestamp),
            small_idr(),
        );
    }
    let observations = drain_observations(&mut sender);

    assert_eq!(observations.len(), 2);
    assert_eq!(observations[0].rtp_timestamp(), observations[1].rtp_timestamp());
    assert_ne!(observations[0].media_time(), observations[1].media_time());
    assert!(observations[0].sequence_number() < observations[1].sequence_number());
}
