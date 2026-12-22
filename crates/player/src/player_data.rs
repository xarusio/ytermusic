use std::{path::PathBuf, time::Duration};

use crate::VOLUME_STEP;

#[derive(Clone)]
pub struct PlayerData {
    total_duration: Option<Duration>,
    current_file: Option<PathBuf>,
    volume: u8,
    muted: bool,
    device_name: Option<String>,
}

impl PlayerData {
    pub fn new(volume: u8) -> Self {
        Self {
            total_duration: None,
            current_file: None,
            volume: volume.min(100),
            muted: false,
            device_name: None,
        }
    }

    /// Changes the volume by the volume step. If positive is true, the volume is increased, otherwise it is decreased.
    /// Automatically unmutes if currently muted.
    pub fn change_volume(&mut self, positive: bool) {
        self.muted = false;
        if positive {
            self.set_volume(self.volume().saturating_add(VOLUME_STEP).min(100));
        } else {
            self.set_volume(self.volume().saturating_sub(VOLUME_STEP));
        }
    }

    /// Returns the stored volume as a f32 between 0.0 and 1.0
    pub fn volume_f32(&self) -> f32 {
        f32::from(self.volume()) / 100.0
    }

    /// Returns the effective output volume as a f32 between 0.0 and 1.0 (0.0 when muted)
    pub fn effective_volume_f32(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            self.volume_f32()
        }
    }

    /// Returns the volume as a u8 between 0 and 100
    pub fn volume(&self) -> u8 {
        self.volume
    }

    /// Sets the volume to the given value (clamped to 0..=100).
    /// Automatically unmutes when setting a positive volume while muted.
    pub fn set_volume(&mut self, volume: u8) {
        let clamped = volume.min(100);
        self.volume = clamped;
        if clamped > 0 && self.muted {
            self.muted = false;
        }
    }

    /// Returns whether playback is currently muted
    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Sets the mute state while preserving stored volume percent
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// Toggles the mute state and returns the new muted status
    pub fn toggle_mute(&mut self) -> bool {
        self.muted = !self.muted;
        self.muted
    }

    /// Returns the selected output device name (`None` means System Default)
    pub fn device_name(&self) -> Option<&str> {
        self.device_name.as_deref()
    }

    /// Sets the selected output device name (`None` means System Default)
    pub fn set_device_name(&mut self, device_name: Option<String>) {
        self.device_name = device_name;
    }

    /// Returns the total duration of the current file
    pub fn total_duration(&self) -> Option<Duration> {
        self.total_duration
    }

    /// Sets the total duration of the current file
    pub fn set_total_duration(&mut self, total_duration: Option<Duration>) {
        self.total_duration = total_duration;
    }

    /// Returns the current file
    pub fn current_file(&self) -> Option<PathBuf> {
        self.current_file.clone()
    }

    /// Sets the current file
    pub fn set_current_file(&mut self, current_file: Option<PathBuf>) {
        self.current_file = current_file;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_unmuted_with_system_default_device() {
        let data = PlayerData::new(65);
        assert_eq!(data.volume(), 65);
        assert!(!data.is_muted());
        assert_eq!(data.device_name(), None);
        assert!((data.volume_f32() - 0.65).abs() < f32::EPSILON);
        assert!((data.effective_volume_f32() - 0.65).abs() < f32::EPSILON);
    }

    #[test]
    fn new_clamps_volume_to_100() {
        let data = PlayerData::new(150);
        assert_eq!(data.volume(), 100);
        assert!((data.effective_volume_f32() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn mute_and_unmute_preserve_stored_volume() {
        let mut data = PlayerData::new(75);
        assert!(data.toggle_mute());
        assert!(data.is_muted());
        assert_eq!(data.volume(), 75);
        assert!((data.volume_f32() - 0.75).abs() < f32::EPSILON);
        assert_eq!(data.effective_volume_f32(), 0.0);

        assert!(!data.toggle_mute());
        assert!(!data.is_muted());
        assert_eq!(data.volume(), 75);
        assert!((data.effective_volume_f32() - 0.75).abs() < f32::EPSILON);

        data.set_muted(true);
        assert!(data.is_muted());
        assert_eq!(data.effective_volume_f32(), 0.0);
        assert_eq!(data.volume(), 75);

        data.set_muted(false);
        assert!(!data.is_muted());
        assert!((data.effective_volume_f32() - 0.75).abs() < f32::EPSILON);
    }

    #[test]
    fn set_volume_positive_while_muted_unmutes() {
        let mut data = PlayerData::new(50);
        data.set_muted(true);
        assert!(data.is_muted());

        data.set_volume(30);
        assert!(!data.is_muted());
        assert_eq!(data.volume(), 30);
        assert!((data.effective_volume_f32() - 0.30).abs() < f32::EPSILON);
    }

    #[test]
    fn set_volume_zero_while_muted_stays_muted() {
        let mut data = PlayerData::new(50);
        data.set_muted(true);

        data.set_volume(0);
        assert!(data.is_muted());
        assert_eq!(data.volume(), 0);
        assert_eq!(data.effective_volume_f32(), 0.0);
    }

    #[test]
    fn change_volume_up_and_down_while_muted_unmutes() {
        let mut data = PlayerData::new(50);
        data.set_muted(true);

        data.change_volume(true);
        assert!(!data.is_muted());
        assert_eq!(data.volume(), 55);
        assert!((data.effective_volume_f32() - 0.55).abs() < f32::EPSILON);

        data.set_muted(true);
        data.change_volume(false);
        assert!(!data.is_muted());
        assert_eq!(data.volume(), 50);
        assert!((data.effective_volume_f32() - 0.50).abs() < f32::EPSILON);

        // Even when stepping down to 0, change_volume unmutes
        data.set_volume(5);
        data.set_muted(true);
        data.change_volume(false);
        assert!(!data.is_muted());
        assert_eq!(data.volume(), 0);
        assert_eq!(data.effective_volume_f32(), 0.0);
    }

    #[test]
    fn change_volume_clamps_at_bounds() {
        let mut data = PlayerData::new(98);
        data.change_volume(true);
        assert_eq!(data.volume(), 100);

        data.set_volume(2);
        data.change_volume(false);
        assert_eq!(data.volume(), 0);
    }

    #[test]
    fn device_name_round_trip() {
        let mut data = PlayerData::new(50);
        assert_eq!(data.device_name(), None);

        data.set_device_name(Some("USB Headphones".to_string()));
        assert_eq!(data.device_name(), Some("USB Headphones"));

        let cloned = data.clone();
        assert_eq!(cloned.device_name(), Some("USB Headphones"));

        data.set_device_name(None);
        assert_eq!(data.device_name(), None);
    }
}
