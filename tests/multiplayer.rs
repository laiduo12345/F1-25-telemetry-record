//! Synthetic EA F1 25 and 2026 Season Pack UDP fixtures. The player occupies
//! the last slot in the car array to exercise the 24-car extension as well.
use f1_ai_engineer::config::AddonConfig;
use f1_ai_engineer::protocol::{DecodedPacket, decode_packet, header::HEADER_SIZE};
use f1_ai_engineer::tracker::TelemetryTracker;

fn cars(fmt: u16) -> usize {
    match fmt {
        2025 => 22,
        2026 => 24,
        _ => unreachable!(),
    }
}

fn packet(fmt: u16, id: u8, uid: u64, size: usize) -> Vec<u8> {
    let mut p = vec![0; size];
    p[..2].copy_from_slice(&fmt.to_le_bytes());
    p[5] = 1;
    p[6] = id;
    p[7..15].copy_from_slice(&uid.to_le_bytes());
    p[27] = (cars(fmt) - 1) as u8;
    p[28] = 255;
    p
}

fn session(fmt: u16, uid: u64) -> DecodedPacket {
    let mut p = packet(fmt, 1, uid, if fmt == 2025 { 753 } else { 926 });
    p[HEADER_SIZE + 3] = 5;
    p[HEADER_SIZE + 6] = 15;
    p[HEADER_SIZE + 125] = 1;
    decode_packet(&p).unwrap()
}

fn laps(fmt: u16, uid: u64, lap: u8, position: u8) -> Vec<u8> {
    let mut p = packet(fmt, 2, uid, HEADER_SIZE + cars(fmt) * 57 + 2);
    for (car, pos) in [(0, 1), (cars(fmt) - 1, position)] {
        let base = HEADER_SIZE + car * 57;
        p[base..base + 4].copy_from_slice(&90_000u32.to_le_bytes());
        p[base + 32] = pos;
        p[base + 33] = lap;
        p[base + 44] = 4;
        p[base + 45] = 2;
    }
    p
}

fn send(fmt: u16, uid: u64) -> DecodedPacket {
    let mut p = packet(fmt, 3, uid, 45);
    p[HEADER_SIZE..HEADER_SIZE + 4].copy_from_slice(b"SEND");
    decode_packet(&p).unwrap()
}

fn classification(fmt: u16, uid: u64) -> Vec<u8> {
    let mut p = packet(fmt, 8, uid, if fmt == 2025 { 1042 } else { 1134 });
    p[HEADER_SIZE] = cars(fmt) as u8;
    let base = HEADER_SIZE + 1 + (cars(fmt) - 1) * 46;
    // P4 from P7, five laps, 12 points, one pit stop, finished.
    p[base..base + 7].copy_from_slice(&[4, 5, 7, 12, 1, 3, 2]);
    p[base + 7..base + 11].copy_from_slice(&83_123u32.to_le_bytes());
    p[base + 11..base + 19].copy_from_slice(&434.875f64.to_le_bytes());
    p[base + 19] = 5;
    p[base + 20] = 1;
    p
}

#[test]
fn online_flags_hide_names_without_hiding_public_timing() {
    for fmt in [2025, 2026] {
        let config = AddonConfig::default();
        let mut tracker = TelemetryTracker::new();
        tracker.ingest(session(fmt, 5), &config);
        tracker.ingest(decode_packet(&laps(fmt, 5, 1, 2)).unwrap(), &config);
        let (stride, name) = if fmt == 2025 { (57, 7) } else { (60, 10) };
        let base = HEADER_SIZE + 1;
        let mut p = packet(fmt, 4, 5, base + cars(fmt) * stride);
        p[HEADER_SIZE] = 2;
        p[base + 1] = 255;
        if fmt == 2026 {
            p[base + 2] = 255;
        }
        p[base + name..base + name + 6].copy_from_slice(b"Driver");
        for (public, show) in [(0, 1), (1, 0), (0, 0)] {
            p[base + name + 32] = public;
            p[base + name + 33] = show;
            let trigger = tracker.ingest(decode_packet(&p).unwrap(), &config);
            assert!(trigger.export_summary);
            let summary = tracker.build_summary(&config, None);
            assert!(summary.session.unwrap().network_game);
            let rp = summary.race_position.unwrap();
            let rival = &rp.cars_ahead[0];
            assert_eq!(rival.position, 1);
            assert_eq!(rival.telemetry_public, Some(public == 1));
            assert_eq!(rival.show_online_names, Some(show == 1));
            assert_eq!(
                rival.driver_name.as_deref(),
                (show == 1).then_some("Driver")
            );
            assert_eq!(rival.last_lap_time_ms, 90_000);
        }
        p[base] = 1; // Temporary AI control doesn't make the gamertag public.
        tracker.ingest(decode_packet(&p).unwrap(), &config);
        assert!(tracker.latest_participants[0].name.is_empty());
    }
}

#[test]
fn official_result_closes_memory_once_in_either_packet_order() {
    for fmt in [2025, 2026] {
        for send_first in [false, true] {
            let config = AddonConfig::default();
            let mut tracker = TelemetryTracker::new();
            tracker.ingest(session(fmt, 5), &config);
            for lap in [1, 2] {
                tracker.ingest(decode_packet(&laps(fmt, 5, lap, 2)).unwrap(), &config);
            }
            if send_first {
                assert!(
                    tracker
                        .ingest(send(fmt, 5), &config)
                        .ended_session
                        .is_none()
                );
                assert!(tracker.take_pending_session_end().is_none());
            }
            let result = decode_packet(&classification(fmt, 5)).unwrap();
            let trigger = tracker.ingest(result.clone(), &config);
            assert!(trigger.export_summary);
            assert!(trigger.auto_strategy.is_none());
            let snap = trigger.ended_session.unwrap();
            assert_eq!(snap.final_position, Some(4));
            assert_eq!(snap.start_position, Some(7));
            assert_eq!(snap.total_cars, Some(cars(fmt) as u8));
            assert_eq!(snap.completed_laps, 5);
            assert_eq!(snap.fastest_valid_lap_ms, Some(83_123));
            assert_eq!(snap.pit_stops, 1);
            let row = tracker
                .build_summary(&config, None)
                .final_classification
                .unwrap();
            assert_eq!(row.total_race_time_s, 434.875);
            assert_eq!(row.penalties_s, 5);
            assert_eq!(row.points, 12);
            assert!(
                tracker
                    .ingest(send(fmt, 5), &config)
                    .ended_session
                    .is_none()
            );
            assert!(
                tracker
                    .ingest(result.clone(), &config)
                    .ended_session
                    .is_none()
            );
            assert!(
                tracker
                    .ingest(session(fmt, 6), &config)
                    .ended_session
                    .is_none()
            );

            // Delayed old-lobby packets must not reset the tracker or leak stale timing.
            tracker.ingest(result, &config);
            let old_lap = laps(fmt, 5, 5, 2);
            tracker.ingest(decode_packet(&old_lap).unwrap(), &config);
            tracker.store_raw_lap_packet(&old_lap);
            assert!(tracker.refresh_race_position_now().is_none());
            assert!(tracker.final_classification.is_none());
            assert_eq!(tracker.session_uid, Some(6));
        }
    }
}

#[test]
fn lost_classification_uses_last_lap_at_uid_change() {
    let config = AddonConfig::default();
    let mut tracker = TelemetryTracker::new();
    tracker.ingest(session(2025, 5), &config);
    for (lap, pos) in [(1, 2), (2, 2), (2, 3)] {
        let p = laps(2025, 5, lap, pos);
        tracker.ingest(decode_packet(&p).unwrap(), &config);
    }
    assert!(
        tracker
            .ingest(send(2025, 5), &config)
            .ended_session
            .is_none()
    );
    let snap = tracker
        .ingest(session(2025, 6), &config)
        .ended_session
        .unwrap();
    assert_eq!(snap.final_position, Some(3));
    assert!(tracker.take_pending_session_end().is_none());
}

#[test]
fn rejects_invalid_or_truncated_final_results() {
    for fmt in [2025, 2026] {
        let mut p = classification(fmt, 1);
        assert!(decode_packet(&p[..p.len() - 1]).is_none());
        p[HEADER_SIZE] = 0;
        assert!(decode_packet(&p).is_none());
        p[HEADER_SIZE] = 25;
        assert!(decode_packet(&p).is_none());
        p[HEADER_SIZE] = 3;
        assert!(decode_packet(&p).is_none());
        p[HEADER_SIZE] = 8;
        p[27] = 255;
        assert!(decode_packet(&p).is_none());
    }
}
