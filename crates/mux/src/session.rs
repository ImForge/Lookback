//! Writes a recording of any length straight to the disk.
//!
//! An MP4 needs an index of all frames, which is only known at the end. If the
//! PC loses power before that, the file would be worthless. So while
//! recording, the file consists of parts of a few seconds that each have an
//! index of their own ("fragmented MP4"). It can be played at any moment.
//!
//! Editors handle such files badly, so the end turns it into a normal MP4: the
//! index of everything is added, and a small box that was kept free at the
//! start becomes the header of one large box around all parts. Nothing has to
//! be copied for that.

use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    time::Duration,
};

use lookback_buffer::Packet;

use crate::{
    Error,
    boxes::{self, Run},
    h264::{self, ParameterSets},
    read::{self, About},
    track::{
        Chunk, FRAMES_PER_PACKET, Format, SAMPLE_RATE, Sample, Track, VIDEO_TIMESCALE, to_ticks,
    },
};

/// A crash can cost this much.
const PART: Duration = Duration::from_secs(2);

/// Times are stored in 32 bits, which is enough for 13 hours.
const LONGEST: Duration = Duration::from_secs(12 * 60 * 60);

/// How long a packet of sound lasts.
const SOUND_LENGTH: Duration =
    Duration::from_nanos(FRAMES_PER_PACKET as u64 * 1_000_000_000 / SAMPLE_RATE as u64);

/// What a session has besides its packets.
#[derive(Debug, Clone)]
pub struct SessionFormat {
    pub width: u16,
    pub height: u16,
    pub frame_duration: Duration,
    /// May be empty if keyframes have them inside.
    pub parameter_sets: Vec<u8>,
    /// The names of the sound tracks.
    pub sound: Vec<String>,
}

/// Packets of one track that are not in the file yet.
#[derive(Default)]
struct Waiting {
    packets: Vec<Packet>,
    /// The time of the first packet of the track.
    start: Option<Duration>,
    /// Everything about the packets that are in the file.
    samples: Vec<Sample>,
    chunks: Vec<Chunk>,
    ticks: u64,
}

impl Waiting {
    /// Takes the packets from before `until` that have another one after them,
    /// because that decides how long they last. `last` is the length of the
    /// last packet once no more will come.
    fn take(&mut self, until: Duration, timescale: u32, last: Option<Duration>) -> Vec<Packet> {
        let mut count = self.packets.partition_point(|packet| packet.time < until);
        if last.is_none() {
            count = count.min(self.packets.len().saturating_sub(1));
        }
        let start = self.start.unwrap_or_default();
        let ticks = |time: Duration| to_ticks(time.saturating_sub(start), timescale);
        for (i, packet) in self.packets[..count].iter().enumerate() {
            let end = match (self.packets.get(i + 1), last) {
                (Some(next), _) => next.time,
                (None, length) => packet.time + length.unwrap_or_default(),
            };
            self.samples.push(Sample {
                size: 0,
                duration: ticks(end).saturating_sub(ticks(packet.time)) as u32,
                keyframe: packet.keyframe,
            });
        }
        self.packets.drain(..count).collect()
    }
}

/// Writes one recording. Without [`finish`](Self::finish), the file still
/// plays, and [`recover`] can finish it later.
pub struct SessionWriter<W> {
    out: W,
    format: SessionFormat,
    sets: ParameterSets,
    /// When the video begins.
    start: Duration,
    /// The video first, then the sound.
    tracks: Vec<Waiting>,
    /// How much was written.
    bytes: u64,
    /// The number of the next part. Zero before the start of the file is there.
    part: u32,
}

impl<W: Write + Seek> SessionWriter<W> {
    /// `first` is the first packet of the video, which must be a keyframe. It
    /// still has to be pushed.
    pub fn new(out: W, format: SessionFormat, first: &Packet) -> Result<Self, Error> {
        if !first.keyframe {
            return Err(Error::NoKeyframe);
        }
        let sets = ParameterSets::find(&first.data)
            .or_else(|| ParameterSets::find(&format.parameter_sets))
            .ok_or(Error::NoParameterSets)?;
        let mut tracks: Vec<Waiting> = Vec::new();
        tracks.resize_with(format.sound.len() + 1, Waiting::default);
        Ok(Self {
            out,
            format,
            sets,
            start: first.time,
            tracks,
            bytes: 0,
            part: 0,
        })
    }

    /// Adds the next packet of a track. Track 0 is the video, and 1 is the
    /// first sound track. Sound from before the video is left out.
    pub fn push(&mut self, track: usize, packet: Packet) -> Result<(), Error> {
        // Sound arrives late, so the newest may be older than the video. Not
        // every player skips the start of a track when the file asks for it.
        if track > 0 && packet.time + SOUND_LENGTH <= self.start {
            return Ok(());
        }
        let waiting = &mut self.tracks[track];
        waiting.start.get_or_insert(packet.time);
        waiting.packets.push(packet);
        // Parts begin on a keyframe, so that players can jump to them.
        let video = &self.tracks[0].packets;
        if track == 0
            && let Some(newest) = video.last()
            && newest.keyframe
            && newest.time - video[0].time >= PART
        {
            if self.length() >= LONGEST {
                return Err(Error::TooLarge);
            }
            let until = newest.time;
            self.write_part(until, false)?;
        }
        Ok(())
    }

    /// About how much of the disk the file takes if it is finished now.
    pub fn bytes(&self) -> u64 {
        let index: usize = self.tracks.iter().map(|t| t.samples.len() * 16).sum();
        self.bytes + index as u64
    }

    /// How long the part that is in the file lasts.
    pub fn length(&self) -> Duration {
        let ticks = self.tracks[0].ticks;
        Duration::from_nanos(ticks * 1_000_000_000 / u64::from(VIDEO_TIMESCALE))
    }

    /// Writes what is left and makes it a normal MP4. Returns its length.
    pub fn finish(mut self) -> Result<Duration, Error> {
        self.write_part(Duration::MAX, true)?;
        let length = self.length();
        if length.is_zero() {
            return Err(Error::Empty);
        }
        let starts = self.tracks.iter().map(|track| track.start);
        let mut tracks = empty_tracks(&self.format, &self.sets, starts);
        for (track, done) in tracks.iter_mut().zip(self.tracks) {
            track.samples = done.samples;
            track.chunks = done.chunks;
        }
        finish(&mut self.out, tracks, self.bytes)?;
        Ok(length)
    }

    /// Writes the video from before `until`, and the sound that has arrived.
    fn write_part(&mut self, until: Duration, is_last: bool) -> Result<(), Error> {
        if self.part == 0 {
            // By now it is known when each sound track begins.
            let starts = self.tracks.iter().map(|track| track.start);
            let tracks = empty_tracks(&self.format, &self.sets, starts);
            let start = [
                boxes::file_type_in_parts(),
                boxes::placeholder(),
                boxes::index_of_parts(&tracks),
            ]
            .concat();
            self.out.write_all(&start)?;
            self.bytes += start.len() as u64;
            self.part = 1;
        }

        let mut data: Vec<Vec<u8>> = Vec::new();
        let mut firsts = Vec::new();
        for (i, track) in self.tracks.iter_mut().enumerate() {
            let first = track.samples.len();
            let (timescale, length, until) = match i {
                0 => (VIDEO_TIMESCALE, self.format.frame_duration, until),
                _ => (SAMPLE_RATE, SOUND_LENGTH, Duration::MAX),
            };
            let packets = track.take(until, timescale, is_last.then_some(length));
            for (packet, sample) in packets.into_iter().zip(&mut track.samples[first..]) {
                let bytes = match i {
                    0 => h264::to_length_prefixed(&packet.data),
                    _ => packet.data.to_vec(),
                };
                sample.size = bytes.len() as u32;
                data.push(bytes);
            }
            firsts.push(first);
        }
        if data.is_empty() {
            return Ok(());
        }

        let runs: Vec<Run> = firsts
            .iter()
            .zip(&self.tracks)
            .map(|(&first, track)| Run {
                samples: &track.samples[first..],
                time: track.ticks,
            })
            .collect();
        let index = boxes::part_index(self.part, &runs);
        let total: usize = data.iter().map(Vec::len).sum();
        self.out.write_all(&index)?;
        self.out.write_all(&boxes::header(b"mdat", total))?;
        for bytes in data {
            self.out.write_all(&bytes)?;
        }
        // Out of our memory, so that only a power cut can cost it.
        self.out.flush()?;

        let mut place = self.bytes + (index.len() + boxes::HEADER_SIZE) as u64;
        for (first, track) in firsts.into_iter().zip(&mut self.tracks) {
            place += track.add_chunk(first, place);
        }
        self.bytes = place;
        self.part += 1;
        Ok(())
    }
}

impl Waiting {
    /// Remembers that the samples from `first` on are at `place` in the file.
    /// Returns how much they take there.
    fn add_chunk(&mut self, first: usize, place: u64) -> u64 {
        let added = &self.samples[first..];
        if added.is_empty() {
            return 0;
        }
        self.ticks += added.iter().map(|s| u64::from(s.duration)).sum::<u64>();
        let bytes = added.iter().map(|s| u64::from(s.size)).sum();
        self.chunks.push(Chunk {
            samples: first..self.samples.len(),
            offset: place,
        });
        bytes
    }
}

/// The tracks in the order they are numbered. `starts` has the time of the
/// first packet of each.
fn empty_tracks<'a>(
    format: &'a SessionFormat,
    sets: &ParameterSets,
    mut starts: impl Iterator<Item = Option<Duration>>,
) -> Vec<Track<'a>> {
    let video_start = starts.next().flatten().unwrap_or_default();
    let video = Format::Video {
        width: format.width,
        height: format.height,
        sets: sets.clone(),
    };
    let mut tracks = vec![Track::empty(video, 0)];
    tracks.extend(format.sound.iter().zip(starts).map(|(name, start)| {
        let early = start.map_or(Duration::ZERO, |start| video_start.saturating_sub(start));
        let skip = to_ticks(early, SAMPLE_RATE) as u32;
        Track::empty(Format::Audio { name }, skip)
    }));
    tracks
}

/// Turns parts that end at `end` into one normal MP4.
fn finish(out: &mut (impl Write + Seek), mut tracks: Vec<Track>, end: u64) -> Result<(), Error> {
    // Sound tracks that stayed empty would only confuse players.
    tracks.retain(|track| !track.samples.is_empty());
    out.seek(SeekFrom::Start(end))?;
    out.write_all(&boxes::index(&tracks, 0))?;
    out.flush()?;
    // Only now that the index is safe, hide the parts from players.
    let start = boxes::file_type_in_parts().len() as u64;
    out.seek(SeekFrom::Start(start))?;
    out.write_all(&boxes::large_header(b"mdat", end - start))?;
    out.flush()?;
    Ok(())
}

/// Finishes a file whose recording was cut short, for example by a crash.
/// Returns its length.
pub fn recover(file: &File) -> Result<Duration, Error> {
    let bytes = file.metadata()?.len();
    let mut reader = BufReader::new(file);
    let mut start = [None, None, None].map(|_: Option<()>| Vec::new());
    for (content, expected) in start.iter_mut().zip([b"ftyp", b"free", b"moov"]) {
        let (name, size) = read::next_box(&mut reader)?;
        if &name != expected {
            return Err(Error::Unknown);
        }
        (&mut reader).take(size).read_to_end(content)?;
    }
    let about = About::read_empty(&start[2]).ok_or(Error::Unknown)?;
    let sets = ParameterSets::find(&about.parameter_sets).ok_or(Error::Unknown)?;
    let format = SessionFormat {
        width: about.width,
        height: about.height,
        frame_duration: Duration::ZERO,
        parameter_sets: Vec::new(),
        sound: about.tracks[1..].iter().map(|t| t.name.clone()).collect(),
    };
    let mut found: Vec<Waiting> = Vec::new();
    found.resize_with(about.tracks.len(), Waiting::default);

    // Go on until the first part that is not complete.
    let mut end = reader.stream_position()?;
    while let Ok((name, size)) = read::next_box(&mut reader) {
        if &name != b"moof" || end + size > bytes {
            break;
        }
        let mut index = Vec::new();
        (&mut reader).take(size).read_to_end(&mut index)?;
        let Ok((_, data)) = read::next_box(&mut reader) else {
            break;
        };
        let place = reader.stream_position()?;
        if place + data > bytes {
            break;
        }
        add_part(&mut found, &index, place).ok_or(Error::Unknown)?;
        reader.seek_relative(data as i64)?;
        end = place + data;
    }
    drop(reader);

    let mut tracks = empty_tracks(&format, &sets, std::iter::repeat(None));
    // The skipped start of each sound track is in the file already.
    for ((track, found), known) in tracks.iter_mut().zip(&mut found).zip(&about.tracks) {
        track.skip = to_ticks(known.skip, SAMPLE_RATE) as u32;
        track.samples = std::mem::take(&mut found.samples);
        track.chunks = std::mem::take(&mut found.chunks);
    }
    let ticks = found[0].ticks;
    if ticks == 0 {
        return Err(Error::Empty);
    }
    file.set_len(end)?;
    finish(&mut BufWriter::new(file), tracks, end)?;
    file.sync_all()?;
    Ok(Duration::from_nanos(
        ticks * 1_000_000_000 / u64::from(VIDEO_TIMESCALE),
    ))
}

/// Reads the index of one part, whose samples start at `place`.
fn add_part(tracks: &mut [Waiting], index: &[u8], mut place: u64) -> Option<()> {
    for (_, run) in read::boxes(index).filter(|&(name, _)| name == b"traf") {
        let number = read::number(read::child(run, b"tfhd")?, 4)?;
        let track = tracks.get_mut(number.checked_sub(1)? as usize)?;
        let first = track.samples.len();
        for sample in read::child(run, b"trun")?.get(12..)?.as_chunks::<12>().0 {
            track.samples.push(Sample {
                duration: read::number(sample, 0)?,
                size: read::number(sample, 4)?,
                keyframe: read::number(sample, 8)? == boxes::KEYFRAME,
            });
        }
        place += track.add_chunk(first, place);
    }
    Some(())
}
