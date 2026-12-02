// SPDX-License-Identifier: GPL-3.0-or-later
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Rower {
    pub connected: bool,
    distance: u32,
    distance_raw: u32,
    distance_wrap: u32,
    strokes: u32,
    strokes_seen: bool,
    stroke_at: Option<Instant>,
    spm: u32,
    cmps: u32,
    calories: u32,
    seconds: u32,
    minutes: u32,
    hours: u32,
    watts: u32,
    bpm: u32,
}

impl Rower {
    pub fn parse(&mut self, line: &str, now: Instant) {
        let Some(bytes) = line.as_bytes().get(..6) else {
            return;
        };
        if &bytes[..2] != b"ID" {
            return;
        }
        let (size, radix) = match &bytes[3..6] {
            b"055" | b"140" | b"14A" | b"088" => (4, 16),
            b"08A" => (6, 16),
            b"1A9" | b"1A0" => (2, 16),
            b"1E1" | b"1E2" | b"1E3" => (2, 10),
            _ => return,
        };
        let Some(raw) = line.get(6..6 + size) else {
            return;
        };
        let Ok(value) = u32::from_str_radix(raw, radix) else {
            return;
        };
        match &bytes[3..6] {
            b"055" => {
                if self.distance_raw >= 64000 && value < 2000 {
                    self.distance_wrap = self.distance_wrap.saturating_add(65536);
                }
                self.distance_raw = value;
                self.distance = self.distance_wrap.saturating_add(value);
            }
            b"140" => {
                if value != self.strokes {
                    if !self.active(now) {
                        self.watts = 0;
                    }
                    self.stroke_at =
                        if self.strokes_seen && value > self.strokes && value - self.strokes <= 3 {
                            Some(now)
                        } else {
                            None
                        };
                }
                if self.strokes_seen && value < self.strokes {
                    self.distance_wrap = 0;
                    self.distance = self.distance_raw;
                }
                self.strokes_seen = true;
                self.strokes = value;
            }
            b"1A9" => self.spm = value,
            b"14A" => self.cmps = value,
            b"08A" => self.calories = value,
            b"1E1" => self.seconds = value,
            b"1E2" => self.minutes = value,
            b"1E3" => self.hours = value,
            b"1A0" => self.bpm = value,
            b"088" if value > 0 => self.watts = value,
            _ => {}
        }
    }

    pub fn active(&self, now: Instant) -> bool {
        self.connected
            && self
                .stroke_at
                .is_some_and(|last| now.saturating_duration_since(last) < Duration::from_secs(7))
    }

    pub fn clear_stale_power(&mut self, now: Instant) {
        if !self.active(now) {
            self.watts = 0;
        }
    }

    pub fn rower_data(&self, now: Instant) -> Vec<u8> {
        let active = self.active(now);
        let has_hr = (30..=240).contains(&self.bpm);
        let flags: u16 = 0x092c | if has_hr { 0x0200 } else { 0 };
        let pace = if active && self.cmps > 0 {
            ((50000.0 / self.cmps as f64).round() as u32).min(u16::MAX as u32) as u16
        } else {
            0
        };
        let mut data = Vec::with_capacity(20);
        data.extend(flags.to_le_bytes());
        data.push(if active {
            (self.spm * 2).min(255) as u8
        } else {
            0
        });
        data.extend((self.strokes as u16).to_le_bytes());
        data.extend(&self.distance.to_le_bytes()[..3]);
        data.extend(pace.to_le_bytes());
        data.extend(
            (if active {
                self.watts.min(32767) as i16
            } else {
                0
            })
            .to_le_bytes(),
        );
        data.extend(((self.calories / 1000).min(u16::MAX as u32) as u16).to_le_bytes());
        data.extend(u16::MAX.to_le_bytes());
        data.push(u8::MAX);
        if has_hr {
            data.push(self.bpm as u8);
        }
        let elapsed = self.hours * 3600 + self.minutes * 60 + self.seconds;
        data.extend((elapsed.min(u16::MAX as u32) as u16).to_le_bytes());
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_active_data_and_heart_rate() {
        let now = Instant::now();
        let mut r = Rower {
            connected: true,
            ..Default::default()
        };
        for line in [
            "IDD1400001",
            "IDD1400002",
            "IDS1A916",
            "IDD14A014A",
            "IDD0880096",
            "IDD0551234",
            "IDT08A000BB8",
            "IDS1A078",
            "IDS1E101",
            "IDS1E202",
            "IDS1E300",
        ] {
            r.parse(line, now);
        }
        assert_eq!(
            r.rower_data(now),
            vec![
                0x2c, 0x0b, 44, 2, 0, 0x34, 0x12, 0, 152, 0, 150, 0, 3, 0, 255, 255, 255, 120, 121,
                0
            ]
        );
        let idle = r.rower_data(now + Duration::from_secs(7));
        assert_eq!(idle[2], 0);
        assert_eq!(&idle[8..12], &[0, 0, 0, 0]);
    }

    #[test]
    fn wraps_distance_and_recognizes_reset() {
        let now = Instant::now();
        let mut r = Rower::default();
        r.parse("IDD1400003", now);
        r.parse("IDD055FFFE", now);
        r.parse("IDD0550002", now);
        assert_eq!(r.distance, 65538);
        r.parse("IDD1400000", now);
        assert_eq!(r.distance, 2);
    }

    #[test]
    fn ignores_invalid_messages_and_omits_invalid_heart_rate() {
        let now = Instant::now();
        let mut r = Rower::default();
        for msg in ["ID", "IDD055", "IDD055XXXX", "P20", "IDS1A01D"] {
            r.parse(msg, now);
        }
        assert_eq!(r.rower_data(now).len(), 19);
        assert_eq!(r.rower_data(now)[..2], [0x2c, 0x09]);
    }
}
