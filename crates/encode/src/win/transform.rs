use std::{
    mem::ManuallyDrop,
    thread,
    time::{Duration, Instant},
};

use lookback_buffer::Packet;
use windows::{Win32::Media::MediaFoundation::*, core::Interface};

use crate::{Error, Result};

/// How long a hardware encoder may take to accept a frame before we skip it.
/// Longer than a frame lasts, so one slow moment does not lose anything.
const BUSY_LIMIT: Duration = Duration::from_millis(50);

/// How long finishing the last frames may take.
const DRAIN_LIMIT: Duration = Duration::from_secs(5);

/// Windows counts media time in units of 100 nanoseconds.
const TICKS_PER_SECOND: u128 = 10_000_000;

/// Moves frames into, and packets out of, a Media Foundation encoder.
///
/// There are two kinds. The software encoder is *synchronous*: give it a
/// frame, then ask for packets until it has no more. Hardware encoders are
/// *asynchronous*: they send an event when they want a frame and another one
/// when a packet is ready.
pub struct Transform {
    transform: IMFTransform,
    /// Only for asynchronous encoders.
    events: Option<IMFMediaEventGenerator>,
    /// How many frames an asynchronous encoder has asked for.
    wanted: u32,
    drained: bool,
}

impl Transform {
    /// Takes a transform whose input and output types are set, and starts it.
    pub fn start(transform: IMFTransform, asynchronous: bool) -> Result<Self> {
        let events = match asynchronous {
            true => Some(transform.cast()?),
            false => None,
        };
        // SAFETY: the types are set, so the transform may start.
        unsafe {
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        }
        Ok(Self {
            transform,
            events,
            wanted: 0,
            drained: false,
        })
    }

    /// Collects finished packets, and waits until a frame can be handed over.
    /// Returns false if the encoder stays too busy for that.
    pub fn wait_until_ready(&mut self, packets: &mut Vec<Packet>) -> Result<bool> {
        if self.events.is_none() {
            return Ok(true);
        }
        self.pump_until(BUSY_LIMIT, packets, |this| this.wanted > 0)
    }

    pub fn push(&mut self, sample: &IMFSample, packets: &mut Vec<Packet>) -> Result<()> {
        // SAFETY: the encoder has room, see `wait_until_ready`.
        unsafe { self.transform.ProcessInput(0, sample, 0)? };
        match self.events {
            Some(_) => self.wanted = self.wanted.saturating_sub(1),
            None => self.pull_all(packets)?,
        }
        Ok(())
    }

    pub fn finish(&mut self, packets: &mut Vec<Packet>) -> Result<()> {
        // SAFETY: plain messages to a running transform.
        unsafe {
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
            self.transform
                .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
        }
        if self.events.is_none() {
            return self.pull_all(packets);
        }
        match self.pump_until(DRAIN_LIMIT, packets, |this| this.drained)? {
            true => Ok(()),
            false => Err(Error::Stuck),
        }
    }

    pub fn parameter_sets(&self) -> Vec<u8> {
        // SAFETY: the buffer has the size that Windows reported.
        let read = || unsafe {
            let format = self.transform.GetOutputCurrentType(0)?;
            let mut sets = vec![0; format.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER)? as usize];
            format.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut sets, None)?;
            windows::core::Result::Ok(sets)
        };
        read().unwrap_or_default()
    }

    /// Handles events until `done`. Returns false if that takes over `limit`.
    #[allow(non_upper_case_globals)] // the event names come from Windows
    fn pump_until(
        &mut self,
        limit: Duration,
        packets: &mut Vec<Packet>,
        done: impl Fn(&Self) -> bool,
    ) -> Result<bool> {
        let deadline = Instant::now() + limit;
        loop {
            while let Some(event) = self.next_event()? {
                match event {
                    METransformNeedInput => self.wanted += 1,
                    METransformHaveOutput => packets.extend(self.pull()?),
                    METransformDrainComplete => self.drained = true,
                    _ => {}
                }
            }
            if done(self) {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn next_event(&self) -> Result<Option<MF_EVENT_TYPE>> {
        let Some(events) = &self.events else {
            return Ok(None);
        };
        // SAFETY: plain calls on valid objects.
        unsafe {
            match events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                Ok(event) => {
                    event.GetStatus()?.ok()?;
                    Ok(Some(MF_EVENT_TYPE(event.GetType()? as i32)))
                }
                Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => Ok(None),
                Err(error) => Err(error.into()),
            }
        }
    }

    fn pull_all(&mut self, packets: &mut Vec<Packet>) -> Result<()> {
        while let Some(packet) = self.pull()? {
            packets.push(packet);
        }
        Ok(())
    }

    /// Takes one packet, or `None` if there is none right now.
    fn pull(&mut self) -> Result<Option<Packet>> {
        loop {
            // SAFETY: the output buffer is set up the way the stream info asks
            // for, and both of its owned fields are released exactly once.
            let (result, sample) = unsafe {
                let info = self.transform.GetOutputStreamInfo(0)?;
                let encoder_allocates = info.dwFlags
                    & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0
                        | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32
                    != 0;
                let sample = match encoder_allocates {
                    true => None,
                    false => {
                        let sample = MFCreateSample()?;
                        sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize)?)?;
                        Some(sample)
                    }
                };
                let mut output = [MFT_OUTPUT_DATA_BUFFER {
                    pSample: ManuallyDrop::new(sample),
                    ..Default::default()
                }];
                let result = self.transform.ProcessOutput(0, &mut output, &mut 0);
                let [output] = output;
                drop(ManuallyDrop::into_inner(output.pEvents));
                (result, ManuallyDrop::into_inner(output.pSample))
            };

            match result.map_err(|error| (error.code(), error)) {
                Ok(()) => return sample.map(|sample| to_packet(&sample)).transpose(),
                Err((MF_E_TRANSFORM_NEED_MORE_INPUT, _)) => return Ok(None),
                // The encoder filled in details of its format, such as the
                // parameter sets. Accept them and ask again.
                Err((MF_E_TRANSFORM_STREAM_CHANGE, _)) => {
                    // SAFETY: plain calls on a valid transform.
                    unsafe {
                        let format = self.transform.GetOutputAvailableType(0, 0)?;
                        self.transform.SetOutputType(0, &format, 0)?;
                    }
                    if self.events.is_some() {
                        // A new event will announce the packet.
                        return Ok(None);
                    }
                }
                Err((_, error)) => return Err(error.into()),
            }
        }
    }
}

fn to_packet(sample: &IMFSample) -> Result<Packet> {
    // SAFETY: the bytes are copied while the buffer is locked, and `Lock`
    // reports how many of them are valid.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut start = std::ptr::null_mut();
        let mut length = 0;
        buffer.Lock(&mut start, None, Some(&mut length))?;
        let data = std::slice::from_raw_parts(start, length as usize).into();
        buffer.Unlock()?;
        Ok(Packet {
            data,
            time: from_ticks(sample.GetSampleTime()?),
            // Missing means "not a keyframe".
            keyframe: sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0,
        })
    }
}

/// Rounded to the nearest tick.
pub fn to_ticks(time: Duration) -> i64 {
    ((time.as_nanos() * TICKS_PER_SECOND + 500_000_000) / 1_000_000_000) as i64
}

fn from_ticks(ticks: i64) -> Duration {
    Duration::from_nanos(ticks.max(0) as u64 * 100)
}
