use std::time::Duration;

use windows::Win32::{
    Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
    Media::Audio::*,
    System::{
        Com::{CLSCTX_ALL, CoCreateInstance, CoIncrementMTAUsage, CoTaskMemFree, STGM_READ},
        Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
    },
};
use windows::core::Result;

use crate::{CHANNELS, SAMPLE_RATE, program};

/// How much sound Windows keeps for us, in units of 100 nanoseconds (200 ms).
/// We only miss something if we fall this far behind.
const BUFFER_LENGTH: i64 = 2_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Everything that plays on the default speakers or headphones.
    PcSound,
    /// The microphone with this name. Without a name, or while that one is not
    /// there, the one that Windows uses.
    Microphone(String),
    /// What one program plays, together with the programs it started. It is
    /// named by its process id.
    Program(u32),
    /// Everything except that.
    AllExcept(u32),
}

/// The time since the PC started, on the clock that Windows also uses to say
/// when a piece of sound was heard.
pub fn system_time() -> Duration {
    let (mut count, mut per_second) = (0, 1);
    // SAFETY: both pointers are valid. These calls cannot fail on any Windows
    // version that Lookback supports.
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut per_second);
    }
    Duration::from_nanos((count as u128 * 1_000_000_000 / per_second as u128) as u64)
}

/// A running recording of one sound device.
pub struct Capture {
    source: Source,
    /// `None` for programs, which are recorded on whatever device they use.
    device_id: Option<String>,
    client: IAudioClient,
    reader: IAudioCaptureClient,
}

impl Capture {
    /// Starts recording. For a device, that is the default one right now.
    ///
    /// Recording programs needs Windows 10 version 2004 or newer.
    pub fn start(source: Source) -> Result<Self> {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS as u16,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * CHANNELS as u32 * 2,
            nBlockAlign: CHANNELS as u16 * 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // Let Windows convert from whatever format the device uses.
        let mut flags =
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if !matches!(source, Source::Microphone(_)) {
            // "Loopback" records what a speaker plays.
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }

        // SAFETY: `format` lives for the whole call, and the client is set up
        // before anything else is asked of it.
        unsafe {
            CoIncrementMTAUsage()?;
            let (client, device_id) = match &source {
                Source::PcSound | Source::Microphone(_) => {
                    let device = find_device(&source)?;
                    let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                    (client, Some(device_id(&device)?))
                }
                Source::Program(id) => (program::client(*id, true)?, None),
                Source::AllExcept(id) => (program::client(*id, false)?, None),
            };
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                BUFFER_LENGTH,
                0,
                &format,
                None,
            )?;
            let reader = client.GetService()?;
            client.Start()?;
            Ok(Self {
                source,
                device_id,
                client,
                reader,
            })
        }
    }

    /// Passes on every piece of sound that has arrived, with the
    /// [`system_time`] at which it was heard. This never waits.
    ///
    /// Fails when the device is unplugged. Start a new capture after that.
    pub fn read(&mut self, mut use_sound: impl FnMut(Duration, &[i16])) -> Result<()> {
        // SAFETY: Windows lends us `frames` frames in the format we asked for,
        // until the matching ReleaseBuffer.
        unsafe {
            while self.reader.GetNextPacketSize()? > 0 {
                let mut data = std::ptr::null_mut();
                let (mut frames, mut flags, mut heard_at) = (0, 0, 0);
                self.reader.GetBuffer(
                    &mut data,
                    &mut frames,
                    &mut flags,
                    None,
                    Some(&mut heard_at),
                )?;
                let has = |flag: _AUDCLNT_BUFFERFLAGS| flags & flag.0 as u32 != 0;
                // Skipped silence is filled in again by the timeline. Sound
                // with a broken time could end up anywhere, so skip that too.
                if frames > 0
                    && !has(AUDCLNT_BUFFERFLAGS_SILENT)
                    && !has(AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR)
                {
                    let samples =
                        std::slice::from_raw_parts(data.cast::<i16>(), frames as usize * CHANNELS);
                    use_sound(Duration::from_nanos(heard_at * 100), samples);
                }
                self.reader.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }

    /// Whether there is now a better device, because the person switched to another device, for example by
    /// plugging in headphones.
    pub fn is_outdated(&self) -> bool {
        let Some(old) = &self.device_id else {
            return false;
        };
        // SAFETY: COM was started in `start`.
        let current = unsafe { find_device(&self.source).and_then(|d| device_id(&d)) };
        current.is_ok_and(|id| id != *old)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: plain call on a valid object.
        let _ = unsafe { self.client.Stop() };
    }
}

/// The names of all connected microphones, as in Windows' sound settings.
pub fn microphones() -> Result<Vec<String>> {
    // SAFETY: COM is started first.
    unsafe {
        CoIncrementMTAUsage()?;
        let found = all_microphones()?;
        Ok(found.into_iter().map(|(name, _)| name).collect())
    }
}

/// # Safety
/// COM must be running.
unsafe fn all_microphones() -> Result<Vec<(String, IMMDevice)>> {
    // SAFETY: the caller started COM, and the numbers are below the count.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devices = devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        (0..devices.GetCount()?)
            .map(|number| {
                let device = devices.Item(number)?;
                let about = device.OpenPropertyStore(STGM_READ)?;
                let name = about.GetValue(&PKEY_Device_FriendlyName)?.to_string();
                Ok((name, device))
            })
            .collect()
    }
}

/// # Safety
/// COM must be running.
unsafe fn find_device(source: &Source) -> Result<IMMDevice> {
    let (flow, wanted) = match source {
        Source::Microphone(name) => (eCapture, name.as_str()),
        _ => (eRender, ""),
    };
    // SAFETY: the caller started COM.
    unsafe {
        if !wanted.is_empty()
            && let Ok(all) = all_microphones()
            && let Some((_, device)) = all.into_iter().find(|(name, _)| name == wanted)
        {
            return Ok(device);
        }
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        devices.GetDefaultAudioEndpoint(flow, eConsole)
    }
}

/// # Safety
/// COM must be running.
unsafe fn device_id(device: &IMMDevice) -> Result<String> {
    // SAFETY: Windows returns a zero terminated string that we must free.
    unsafe {
        let id = device.GetId()?;
        let text = String::from_utf16_lossy(id.as_wide());
        CoTaskMemFree(Some(id.0.cast()));
        Ok(text)
    }
}
