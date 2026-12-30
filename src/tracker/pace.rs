//! Paired green-flag race pace. The two cars need not cross the line together.
//! Store each car's completed laps by number, then compare like-for-like laps.
use super::{RacePositionExport, weather_tier};
use crate::protocol::header::HEADER_SIZE;
use crate::protocol::types::{
    GridCarLapSnapshot, GridParticipantSnapshot, LapDataSnapshot, MAX_GRID_CARS, SessionSnapshot,
    is_race_session,
};
use crate::protocol::v2025::{LAP_CAR_SIZE, MAX_CARS_2025};

const WINDOW: usize = 5;
const MIN_PAIRS: usize = 3;

#[derive(Debug, Default, Clone, Copy)]
struct Driver {
    lap: u8,
    stops: u8,
    partial: bool,
    // Newest first. Keep one extra lap to allow a staggered finish-line crossing.
    times: [(u8, u32); WINDOW + 1],
}

impl Driver {
    fn observe(&mut self, lap: u8, stops: u8, last_ms: u32, clean: bool) {
        // Losing a car, a pit visit, or a bad lap breaks continuity. On re-entry
        // discard the first partial lap too, including the out-lap.
        if !clean || lap == 0 {
            *self = Self::default();
            return;
        }
        if self.lap == lap && self.stops == stops {
            return;
        }
        let continuous =
            self.lap != 0 && self.lap.checked_add(1) == Some(lap) && self.stops == stops;
        if continuous && !self.partial && self.lap > 1 && (30_000..=300_000).contains(&last_ms) {
            self.times.rotate_right(1);
            self.times[0] = (self.lap, last_ms);
        } else {
            self.times = [(0, 0); WINDOW + 1];
        }
        self.partial = !continuous;
        self.lap = lap;
        self.stops = stops;
    }

    fn compare(&self, rival: &Self) -> Option<(i32, u8, bool)> {
        if self.lap.abs_diff(rival.lap) > 1 {
            return None;
        }
        let mut pairs = [(0, 0); WINDOW];
        let mut n = 0;
        for &(lap, ms) in &self.times {
            if lap == 0 || n == WINDOW {
                break;
            }
            if let Some(&(_, other)) = rival.times.iter().find(|&&(l, _)| l == lap) {
                pairs[n] = (ms as i32, other as i32);
                n += 1;
            }
        }
        if n < MIN_PAIRS {
            return None;
        }

        // A spin or a slow lap from traffic can skew either car's pace. Exclude
        // entire pairs if either time differs by over 5% from that car's median.
        let own = median(&mut pairs.map(|p| p.0)[..n]);
        let other = median(&mut pairs.map(|p| p.1)[..n]);
        let mut deltas = [0; WINDOW];
        let mut used = 0;
        for &(a, b) in &pairs[..n] {
            if (a - own).abs() * 20 <= own && (b - other).abs() * 20 <= other {
                deltas[used] = b - a;
                used += 1;
            }
        }
        if used < MIN_PAIRS {
            return None;
        }
        let delta = median(&mut deltas[..used]);
        let agreeing = deltas[..used]
            .iter()
            .filter(|d| d.signum() == delta.signum())
            .count();
        // Don't extrapolate a tiny or frequently reversing advantage.
        let stable = delta.abs() >= 100 && agreeing * 3 >= used * 2;
        Some((delta, used as u8, stable))
    }
}

fn median(values: &mut [i32]) -> i32 {
    values.sort_unstable();
    (values[(values.len() - 1) / 2] + values[values.len() / 2]) / 2
}

#[derive(Debug, Default)]
pub(super) struct Pace {
    drivers: [Driver; MAX_GRID_CARS],
    green: bool,
}

impl Pace {
    pub(super) fn session(&mut self, old: Option<&SessionSnapshot>, next: &SessionSnapshot) {
        let green = is_race_session(next.session_type_id)
            && !next.is_spectating
            && next.safety_car_status_id == 0;
        if !green
            || old.is_some_and(|s| {
                s.track_id != next.track_id
                    || s.session_type_id != next.session_type_id
                    || s.num_red_flag_periods != next.num_red_flag_periods
                    || s.num_safety_car_periods != next.num_safety_car_periods
                    || s.num_virtual_safety_car_periods != next.num_virtual_safety_car_periods
                    || weather_tier(s.weather_id) != weather_tier(next.weather_id)
            })
        {
            self.reset();
        }
        self.green = green;
    }

    pub(super) fn reset(&mut self) {
        self.drivers.fill(Driver::default());
    }

    pub(super) fn participants(
        &mut self,
        old: &[GridParticipantSnapshot],
        new: &[GridParticipantSnapshot],
    ) {
        for (i, driver) in self.drivers.iter_mut().enumerate() {
            if old.get(i) != new.get(i) {
                *driver = Driver::default();
            }
        }
    }

    // Full-grid snapshots arrive on the player's lap transitions. Repeated
    // observations of the same lap never increase the sample count.
    pub(super) fn grid(&mut self, grid: &[GridCarLapSnapshot], player: u8, invalid: bool) {
        if !self.green {
            return;
        }
        for car in grid {
            if let Some(driver) = self.drivers.get_mut(usize::from(car.car_index)) {
                driver.observe(
                    car.current_lap_num,
                    car.num_pit_stops,
                    car.last_lap_time_ms,
                    car.result_status == 2
                        && car.pit_status == 0
                        && !(player == car.car_index && invalid),
                );
            }
        }
    }

    // A rival can finish their lap or enter and leave the pits between two
    // full-grid snapshots. Scan the shared 57-byte row without heap allocation
    // when the receiver stores each raw lap packet. No work on dashboard reads.
    pub(super) fn raw_laps(&mut self, raw: &[u8], format: u16) {
        let slots = if format == 2025 {
            MAX_CARS_2025
        } else {
            MAX_GRID_CARS
        };
        if !self.green || raw.len() < HEADER_SIZE + slots * LAP_CAR_SIZE + 2 {
            return;
        }
        let rows = raw[HEADER_SIZE..].chunks_exact(LAP_CAR_SIZE).take(slots);
        for (driver, row) in self.drivers.iter_mut().zip(rows) {
            let clean = row[32] > 0
                && row[34] == 0
                && row[37] == 0
                && matches!(row[44], 1 | 4)
                && row[45] == 2;
            driver.observe(
                row[33],
                row[35],
                u32::from_le_bytes([row[0], row[1], row[2], row[3]]),
                clean,
            );
        }
    }

    pub(super) fn annotate(
        &self,
        grid: &mut RacePositionExport,
        player: u8,
        lap: LapDataSnapshot,
        session: &SessionSnapshot,
    ) {
        let Some(own) = self.drivers.get(usize::from(player)) else {
            return;
        };
        if !self.green || session.game_paused || own.lap == 0 || own.lap != grid.current_lap_num {
            return;
        }
        let left = f32::from(session.total_laps.saturating_sub(own.lap)) + 1.0
            - lap.lap_distance_m / f32::from(session.track_length_m.max(1));
        for entry in grid
            .cars_ahead
            .iter_mut()
            .chain(&mut grid.cars_behind)
            .chain(&mut grid.teammate)
        {
            let Some(rival) = self.drivers.get(usize::from(entry.car_index)) else {
                continue;
            };
            if rival.lap != entry.current_lap_num {
                continue;
            }
            let Some((delta, count, stable)) = own.compare(rival) else {
                continue;
            };
            entry.pace_delta_s_per_lap = Some(delta as f32 / 1000.0);
            entry.pace_samples = Some(count);
            // Signed gaps are negative for cars ahead. A positive quotient
            // means the following car is catching the leading one.
            if stable
                && entry.laps_delta == 0
                && session.total_laps >= own.lap
                && session.track_length_m > 0
                && lap.lap_distance_m >= 0.0
            {
                let eta = -(entry.delta_ms as f32) / delta as f32;
                if eta > 0.0 && eta <= left {
                    entry.estimated_laps_to_catch = Some(eta);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AddonConfig;
    use crate::protocol::{decode_packet, decode_packet_with_options};
    use crate::tracker::TelemetryTracker;

    #[test]
    fn paired_median_rejects_outliers_gaps_and_pits() {
        let mut own = Driver::default();
        let mut other = Driver::default();
        for lap in 1..=7 {
            own.observe(lap, 0, 90_000, true);
            other.observe(lap, 0, if lap == 5 { 101_000 } else { 90_500 }, true);
        }
        assert_eq!(own.compare(&other), Some((500, 4, true)));
        assert_eq!(other.compare(&own), Some((-500, 4, true)));

        let mut missed = other;
        missed.observe(9, 0, 90_500, true);
        assert_eq!(missed.times[0], (0, 0));
        let mut pit = other;
        pit.observe(7, 0, 90_500, false);
        assert_eq!(own.compare(&pit), None);
        pit.observe(7, 1, 90_500, true);
        pit.observe(8, 1, 90_500, true);
        assert_eq!(pit.times[0], (0, 0)); // Out-lap.
        other.observe(6, 0, 90_500, true);
        assert_eq!(own.compare(&other), None); // Rewind.
    }

    #[test]
    fn small_or_inconsistent_advantages_cannot_predict_a_catch() {
        let mut own = Driver::default();
        let mut other = Driver::default();
        for lap in 1..=7 {
            own.observe(lap, 0, 90_000, true);
            other.observe(lap, 0, if lap % 2 == 0 { 89_500 } else { 90_500 }, true);
        }
        assert_eq!(own.compare(&other), Some((500, 5, false)));
        for lap in 8..=12 {
            own.observe(lap, 0, 90_000, true);
            other.observe(lap, 0, 90_050, true);
        }
        assert_eq!(own.compare(&other), Some((50, 5, false)));
    }

    fn packet(format: u16, id: u8, size: usize) -> Vec<u8> {
        let mut buf = vec![0; size];
        buf[..2].copy_from_slice(&format.to_le_bytes());
        buf[5] = 1;
        buf[6] = id;
        buf[7] = 1;
        buf[27] = 1; // Player is P2 in slot 1.
        buf
    }

    fn race(format: u16) -> Vec<u8> {
        let mut buf = packet(format, 1, 753);
        buf[HEADER_SIZE + 3] = 40;
        buf[HEADER_SIZE + 4..HEADER_SIZE + 6].copy_from_slice(&5000u16.to_le_bytes());
        buf[HEADER_SIZE + 6] = 15;
        buf[HEADER_SIZE + 125] = 1;
        buf
    }

    fn laps(format: u16, lap: u8, behind_lap: u8) -> Vec<u8> {
        let cars = if format == 2025 {
            MAX_CARS_2025
        } else {
            MAX_GRID_CARS
        };
        let mut buf = packet(format, 2, HEADER_SIZE + cars * LAP_CAR_SIZE + 2);
        for (idx, time) in [90_500u32, 90_000, 89_500].into_iter().enumerate() {
            let base = HEADER_SIZE + idx * LAP_CAR_SIZE;
            buf[base..base + 4].copy_from_slice(&time.to_le_bytes());
            if idx > 0 {
                buf[base + 14..base + 16].copy_from_slice(&2000u16.to_le_bytes());
            }
            buf[base + 32] = idx as u8 + 1;
            buf[base + 33] = if idx == 2 { behind_lap } else { lap };
            buf[base + 44] = 4;
            buf[base + 45] = 2;
        }
        buf
    }

    #[test]
    fn staggered_crossings_refresh_both_directions_in_live_and_summary() {
        let config = AddonConfig::default();
        for format in [2025, 2026] {
            let mut tracker = TelemetryTracker::new();
            let mut session = race(format);
            tracker.ingest(decode_packet(&session).unwrap(), &config);
            for lap in 1..=5 {
                let buf = laps(format, lap, lap.min(4));
                tracker.ingest(decode_packet(&buf).unwrap(), &config);
                tracker.store_raw_lap_packet(&buf);
            }
            let grid = tracker.build_summary(&config, None).race_position.unwrap();
            assert_eq!(grid.cars_ahead[0].pace_delta_s_per_lap, Some(0.5));
            assert_eq!(grid.cars_ahead[0].estimated_laps_to_catch, Some(4.0));
            assert_eq!(grid.cars_behind[0].pace_samples, None);

            // Mid-lap frames have only the player decoded, but the receiver also
            // gets the complete raw packet. Neither repeats nor reads add samples.
            let mut buf = laps(format, 5, 5);
            for _ in 0..3 {
                tracker.ingest(decode_packet_with_options(&buf, false).unwrap(), &config);
                tracker.store_raw_lap_packet(&buf);
                let grid = tracker.refresh_race_position_now().unwrap();
                assert_eq!(grid.cars_behind[0].pace_delta_s_per_lap, Some(-0.5));
                assert_eq!(grid.cars_behind[0].pace_samples, Some(3));
                assert_eq!(grid.cars_behind[0].estimated_laps_to_catch, Some(4.0));
            }
            buf[HEADER_SIZE + 2 * LAP_CAR_SIZE + 34] = 1;
            tracker.store_raw_lap_packet(&buf);
            let grid = tracker.refresh_race_position_now().unwrap();
            assert_eq!(grid.cars_behind[0].pace_samples, None);
            assert_eq!(grid.cars_ahead[0].pace_samples, Some(3));

            let mut staggered = laps(format, 6, 6);
            tracker.ingest(decode_packet(&staggered).unwrap(), &config);
            tracker.store_raw_lap_packet(&staggered);
            staggered[HEADER_SIZE + 33] = 7;
            tracker.ingest(
                decode_packet_with_options(&staggered, false).unwrap(),
                &config,
            );
            tracker.store_raw_lap_packet(&staggered);
            let grid = tracker.refresh_race_position_now().unwrap();
            assert_eq!(grid.cars_ahead[0].pace_samples, Some(4));
            assert_eq!(grid.cars_ahead[0].estimated_laps_to_catch, None);

            session[HEADER_SIZE + 124] = 2;
            tracker.ingest(decode_packet(&session).unwrap(), &config);
            let grid = tracker.build_race_position().unwrap();
            assert_eq!(grid.cars_ahead[0].pace_samples, None);
        }
    }
}
