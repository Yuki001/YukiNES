use sdl3_sys::audio::*;
use sdl3_sys::error::SDL_GetError;
use sdl3_sys::init::{SDL_InitSubSystem, SDL_QuitSubSystem, SDL_INIT_AUDIO};
use sdl3_sys::stdinc::SDL_free;
use std::ffi::CStr;
use std::ptr::{null_mut, NonNull};
use std::rc::Rc;

/// Owns one SDL subsystem reference until the emulation thread exits.
#[derive(Clone)]
pub struct AudioSubsystem {
    _lifetime: Rc<InitializedAudio>,
}

struct InitializedAudio;

impl AudioSubsystem {
    pub fn init() -> Result<Self, String> {
        checked(unsafe { SDL_InitSubSystem(SDL_INIT_AUDIO) })?;
        Ok(Self {
            _lifetime: Rc::new(InitializedAudio),
        })
    }

    pub fn open(&self, rate: i32, channels: i32, name: &str) -> Result<AudioStream, String> {
        AudioStream::open(self.clone(), rate, channels, name)
    }
}

/// Names of the available SDL3 playback devices (empty when unavailable).
pub fn enumerate_playback_devices() -> Vec<String> {
    let mut names = Vec::new();
    unsafe {
        let mut count = 0;
        let ids = SDL_GetAudioPlaybackDevices(&mut count);
        if ids.is_null() {
            return names;
        }
        for &id in std::slice::from_raw_parts(ids, count.max(0) as usize) {
            let ptr = SDL_GetAudioDeviceName(id);
            if ptr.is_null() {
                continue;
            }
            let name = CStr::from_ptr(ptr).to_string_lossy().into_owned();
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
        SDL_free(ids.cast());
    }
    names
}

impl Drop for InitializedAudio {
    fn drop(&mut self) {
        unsafe { SDL_QuitSubSystem(SDL_INIT_AUDIO) };
    }
}

/// The stream owns its SDL logical device.
pub struct AudioStream {
    stream: NonNull<SDL_AudioStream>,
    _subsystem: AudioSubsystem,
}

impl AudioStream {
    fn open(
        subsystem: AudioSubsystem,
        rate: i32,
        channels: i32,
        name: &str,
    ) -> Result<Self, String> {
        let spec = SDL_AudioSpec {
            format: SDL_AUDIO_S16,
            channels,
            freq: rate,
        };
        unsafe {
            let mut id = SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK;
            if !name.is_empty() {
                let mut count = 0;
                let ids = SDL_GetAudioPlaybackDevices(&mut count);
                if !ids.is_null() {
                    let devices = std::slice::from_raw_parts(ids, count.max(0) as usize);
                    if let Some(device) = devices.iter().find(|&&id| {
                        let ptr = SDL_GetAudioDeviceName(id);
                        !ptr.is_null() && CStr::from_ptr(ptr).to_bytes() == name.as_bytes()
                    }) {
                        id = *device;
                    }
                    SDL_free(ids.cast());
                }
            }
            NonNull::new(SDL_OpenAudioDeviceStream(id, &spec, None, null_mut()))
                .map(|stream| Self {
                    stream,
                    _subsystem: subsystem,
                })
                .ok_or_else(error)
        }
    }

    pub fn put(&self, samples: &[i16]) -> Result<(), String> {
        let len = i32::try_from(std::mem::size_of_val(samples)).map_err(|e| e.to_string())?;
        checked(unsafe {
            SDL_PutAudioStreamData(self.stream.as_ptr(), samples.as_ptr().cast(), len)
        })
    }

    pub fn queued_bytes(&self) -> Result<usize, String> {
        usize::try_from(unsafe { SDL_GetAudioStreamQueued(self.stream.as_ptr()) })
            .map_err(|_| error())
    }

    pub fn set_frequency_ratio(&self, ratio: f32) -> Result<(), String> {
        checked(unsafe { SDL_SetAudioStreamFrequencyRatio(self.stream.as_ptr(), ratio) })
    }

    pub fn set_gain(&self, gain: f32) -> Result<(), String> {
        checked(unsafe { SDL_SetAudioStreamGain(self.stream.as_ptr(), gain) })
    }

    pub fn resume(&self) -> Result<(), String> {
        checked(unsafe { SDL_ResumeAudioStreamDevice(self.stream.as_ptr()) })
    }

    pub fn clear_and_pause(&self) -> Result<(), String> {
        unsafe {
            checked(SDL_PauseAudioStreamDevice(self.stream.as_ptr()))?;
            checked(SDL_ClearAudioStream(self.stream.as_ptr()))
        }
    }
}

impl Drop for AudioStream {
    fn drop(&mut self) {
        unsafe {
            SDL_DestroyAudioStream(self.stream.as_ptr());
        }
    }
}

fn checked(success: bool) -> Result<(), String> {
    if success {
        Ok(())
    } else {
        Err(error())
    }
}

fn error() -> String {
    unsafe {
        CStr::from_ptr(SDL_GetError())
            .to_string_lossy()
            .into_owned()
    }
}
