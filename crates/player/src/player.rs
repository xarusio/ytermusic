use flume::Sender;
use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source};

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use stream_source::{IsComplete, StreamingSource};

use crate::{PlayError, PlayerData, PlayerOptions, SEEK_STEP};

pub struct Player {
    sink: Sink,
    stream: OutputStream,
    data: PlayerData,
    error_sender: Sender<PlayError>,
    options: PlayerOptions,
    streaming: Option<Streaming>,
}

/// The song playing while it downloads.
struct Streaming {
    partial_path: PathBuf,
    final_path: PathBuf,
    is_complete: IsComplete,
}

impl Player {
    fn try_from_device(device: rodio::cpal::Device) -> Result<OutputStream, PlayError> {
        // In rodio 0.21, try_from_device is available on OutputStream
        OutputStreamBuilder::default()
            .with_device(device)
            .open_stream()
            .map_err(PlayError::StreamError)
    }

    /// Try to create a stream from the default device, falling back to others
    fn try_default() -> Result<OutputStream, PlayError> {
        // Use rodio's internal cpal re-export
        let host = rodio::cpal::default_host();

        let default_device = host
            .default_output_device()
            .ok_or(PlayError::StreamError(rodio::StreamError::NoDevice))?;

        Self::try_from_device(default_device).or_else(|original_err| {
            let devices = host.output_devices().map_err(|_| original_err)?;

            for d in devices {
                if let Ok(res) = Self::try_from_device(d) {
                    return Ok(res);
                }
            }
            Err(PlayError::StreamError(rodio::StreamError::NoDevice))
        })
    }

    /// Try to create a stream from a named CPAL output device
    fn try_by_name(name: &str) -> Result<OutputStream, PlayError> {
        let host = rodio::cpal::default_host();
        let devices = host
            .output_devices()
            .map_err(|_| PlayError::StreamError(rodio::StreamError::NoDevice))?;

        for device in devices {
            if device.name().ok().as_deref() == Some(name) {
                return Self::try_from_device(device);
            }
        }

        Err(PlayError::StreamError(rodio::StreamError::NoDevice))
    }

    /// Lists available audio output device names without panicking if no host or devices exist.
    pub fn list_output_devices() -> Vec<String> {
        let host = rodio::cpal::default_host();
        let Ok(devices) = host.output_devices() else {
            return Vec::new();
        };

        let mut names = Vec::new();
        for device in devices {
            if let Ok(name) = device.name() {
                if !name.is_empty() && !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }

    pub fn new(error_sender: Sender<PlayError>, options: PlayerOptions) -> Result<Self, PlayError> {
        let stream = Self::try_default()?;

        // sink::try_new requires a reference to the handle
        let sink = Sink::connect_new(stream.mixer());
        let data = PlayerData::new(options.initial_volume());

        sink.set_volume(data.effective_volume_f32());

        Ok(Self {
            sink,
            stream,
            error_sender,
            data,
            options,
            streaming: None,
        })
    }

    pub fn update(&self) -> Result<Self, PlayError> {
        let mut data = self.data.clone();
        let stream = match data.device_name() {
            Some(name) => match Self::try_by_name(name) {
                Ok(stream) => stream,
                Err(_) => {
                    data.set_device_name(None);
                    Self::try_default()?
                }
            },
            None => Self::try_default()?,
        };
        let sink = Sink::connect_new(stream.mixer());

        sink.set_volume(data.effective_volume_f32());

        Ok(Self {
            sink,
            stream,
            error_sender: self.error_sender.clone(),
            data,
            options: self.options.clone(),
            streaming: None,
        })
    }

    pub fn current_device_name(&self) -> Option<&str> {
        self.data.device_name()
    }

    pub fn switch_device(&mut self, device_name: Option<&str>) -> Result<(), PlayError> {
        let stream = match device_name {
            Some(name) => Self::try_by_name(name)?,
            None => Self::try_default()?,
        };

        let was_active = !self.is_finished();
        let was_paused = self.is_paused();
        let elapsed = self.elapsed();
        let current_file = self.data.current_file();
        let streaming = self.streaming.take();

        let new_sink = Sink::connect_new(stream.mixer());
        new_sink.set_volume(self.data.effective_volume_f32());

        self.stop();
        self.sink = new_sink;
        self.stream = stream;
        self.data.set_device_name(device_name.map(str::to_owned));

        if was_active {
            if let Some(streaming) = streaming {
                if (streaming.is_complete)() && streaming.final_path.exists() {
                    self.play_at(&streaming.final_path, elapsed)?;
                    if was_paused {
                        self.pause();
                    }
                } else if streaming.partial_path.exists() {
                    self.play_streaming(
                        &streaming.partial_path,
                        &streaming.final_path,
                        streaming.is_complete,
                    )?;
                    if was_paused {
                        self.pause();
                    }
                } else if streaming.final_path.exists() {
                    self.play_at(&streaming.final_path, elapsed)?;
                    if was_paused {
                        self.pause();
                    }
                }
            } else if let Some(file) = current_file {
                if file.exists() {
                    self.play_at(&file, elapsed)?;
                    if was_paused {
                        self.pause();
                    }
                }
            }
        }

        Ok(())
    }

    pub fn is_muted(&self) -> bool {
        self.data.is_muted()
    }

    pub fn toggle_mute(&mut self) -> bool {
        let muted = self.data.toggle_mute();
        self.sink.set_volume(self.data.effective_volume_f32());
        muted
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.data.set_muted(muted);
        self.sink.set_volume(self.data.effective_volume_f32());
    }

    pub fn change_volume(&mut self, positive: bool) {
        self.data.change_volume(positive);
        self.sink.set_volume(self.data.effective_volume_f32());
    }

    pub fn is_finished(&self) -> bool {
        self.sink.empty()
    }

    pub fn play_at(&mut self, path: &Path, time: Duration) -> Result<(), PlayError> {
        log::info!("Playing file: {:?} at time: {:?}", path, time);
        self.play(path)?;
        if let Err(e) = self.sink.try_seek(time) {
            log::error!("Seek error: {}", e);
            let _ = self.error_sender.send(PlayError::SeekError(e));
        }

        Ok(())
    }

    pub fn play(&mut self, path: &Path) -> Result<(), PlayError> {
        log::info!("Playing file: {:?}", path);
        self.data.set_current_file(Some(path.to_path_buf()));
        self.streaming = None;

        self.stop();

        let file = File::open(path).map_err(PlayError::Io)?;

        if file.metadata().map(|m| m.len()).unwrap_or(0) == 0 {
            return Err(PlayError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "File is empty",
            )));
        }

        let decoder = Decoder::new(file).map_err(PlayError::DecoderError)?;

        self.data.set_total_duration(decoder.total_duration());

        // Check if sink is detached or empty and recreate if necessary
        if self.sink.empty() {
            // Using try_new with the stored handle
            self.sink = Sink::connect_new(self.stream.mixer());
        }

        self.sink.set_volume(self.data.effective_volume_f32());
        self.sink.append(decoder);

        Ok(())
    }

    /// Plays `partial_path` while it is being downloaded. `final_path` is where
    /// the finished file lands, it is used for seeking once the download is done.
    pub fn play_streaming(
        &mut self,
        partial_path: &Path,
        final_path: &Path,
        is_complete: IsComplete,
    ) -> Result<(), PlayError> {
        log::info!("Streaming file: {:?}", partial_path);
        let source = StreamingSource::open(partial_path, is_complete.clone())
            .map_err(PlayError::StreamOpen)?;

        self.stop();
        self.data.set_current_file(Some(final_path.to_path_buf()));
        self.data.set_total_duration(source.total_duration());
        self.streaming = Some(Streaming {
            partial_path: partial_path.to_path_buf(),
            final_path: final_path.to_path_buf(),
            is_complete,
        });

        if self.sink.empty() {
            self.sink = Sink::connect_new(self.stream.mixer());
        }

        self.sink.set_volume(self.data.effective_volume_f32());
        self.sink.append(source);

        Ok(())
    }

    pub fn stop(&mut self) {
        // rodio 0.21: To stop, you can clear the sink.
        if !self.sink.empty() {
            self.sink.clear();
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.sink.get_pos()
    }

    pub fn duration(&self) -> Option<f64> {
        self.data
            .total_duration()
            .map(|duration| duration.as_secs_f64())
    }

    pub fn toggle_playback(&mut self) {
        if self.sink.is_paused() {
            self.sink.play();
        } else {
            self.sink.pause();
        }
    }

    pub fn seek_fw(&mut self) {
        let current_elapsed = self.elapsed();
        let new_pos = current_elapsed + SEEK_STEP;

        self.seek_to(new_pos);
    }

    pub fn seek_bw(&mut self) {
        let current_elapsed = self.elapsed();
        let new_pos = current_elapsed.saturating_sub(SEEK_STEP);
        self.seek_to(new_pos);
    }

    pub fn seek_to(&mut self, time: Duration) {
        log::info!("Seek to: {:?}", time);
        if self.is_finished() {
            return;
        }
        if let Some(streaming) = &self.streaming {
            // A partial file can't be seeked: switch to the finished file if it is there.
            if !(streaming.is_complete)() {
                log::info!("Seek ignored, the song is still downloading");
                return;
            }
            let final_path = streaming.final_path.clone();
            if let Err(e) = self.play_at(&final_path, time) {
                log::error!("Error playing file: {:?}", e);
                let _ = self.error_sender.send(e);
            }
            return;
        }
        let file = self.data.current_file().expect("Current file not set");

        if let Err(e) = self.sink.try_seek(time) {
            log::error!("Seek error: {}", e);
            let _ = self.error_sender.send(PlayError::SeekError(e));
        } else {
            // If the sink is finished, we need to reset the music
            // This happens when the user seeks to the start of the song before the buffer.
            if self.is_finished() {
                log::info!("Sink is finished while seeking, resetting the music");
                if let Err(e) = self.play_at(&file, time) {
                    log::error!("Error playing file: {:?}", e);
                    let _ = self.error_sender.send(e);
                }
            }
        }
    }

    pub fn percentage(&self) -> f64 {
        self.duration().map_or(0.0, |duration| {
            let elapsed = self.elapsed().as_secs_f64();
            elapsed / duration
        })
    }

    pub fn volume_percent(&self) -> u8 {
        self.data.volume()
    }

    pub fn volume(&self) -> i32 {
        self.data.volume().into()
    }

    pub fn volume_up(&mut self) {
        self.change_volume(true);
    }

    pub fn volume_down(&mut self) {
        self.change_volume(false);
    }

    pub fn set_volume(&mut self, mut volume: i32) {
        volume = volume.clamp(0, 100);
        self.data.set_volume(volume as u8);
        self.sink.set_volume(self.data.effective_volume_f32());
    }

    pub fn pause(&mut self) {
        if !self.sink.is_paused() {
            self.toggle_playback();
        }
    }

    pub fn resume(&mut self) {
        if self.sink.is_paused() {
            self.toggle_playback();
        }
    }

    pub fn is_paused(&self) -> bool {
        self.sink.is_paused()
    }

    pub fn seek(&mut self, secs: i64) {
        if secs.is_positive() {
            self.seek_fw();
        } else {
            self.seek_bw();
        }
    }

    pub fn get_progress(&self) -> (f64, u32, u32) {
        let position = self.elapsed();
        let duration = self.duration().unwrap_or(99.0) as u32;
        let percent = self.percentage() * 100.0;
        (percent.min(100.0), position.as_secs() as u32, duration)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_output_devices_does_not_panic_in_headless_env() {
        let devices = Player::list_output_devices();
        for name in &devices {
            assert!(!name.is_empty());
        }
    }

    #[test]
    fn try_by_name_returns_no_device_for_unknown_name() {
        let result = Player::try_by_name("__ytermusic_nonexistent_audio_device__");
        assert!(matches!(
            result,
            Err(PlayError::StreamError(rodio::StreamError::NoDevice))
        ));
    }
}
