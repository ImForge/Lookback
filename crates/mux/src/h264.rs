//! H.264 video is a list of units. Encoders put a start code (`0 0 1` or
//! `0 0 0 1`) before each one, while MP4 wants the unit's length there.

const UNIT_KIND_SPS: u8 = 7;
const UNIT_KIND_PPS: u8 = 8;
const UNIT_KIND_DELIMITER: u8 = 9;

/// The sequence (SPS) and picture (PPS) parameter sets: the picture size and
/// the coding tools a decoder must set up before the first frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterSets {
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
}

impl ParameterSets {
    pub fn find(data: &[u8]) -> Option<Self> {
        let find = |wanted| units(data).find(|unit| kind(unit) == wanted);
        Some(Self {
            // The MP4 index copies bytes 1 to 3 of the SPS, so they must exist.
            sps: find(UNIT_KIND_SPS).filter(|sps| sps.len() >= 4)?.to_vec(),
            pps: find(UNIT_KIND_PPS)?.to_vec(),
        })
    }
}

/// Swaps start codes for lengths. Parameter sets and delimiters are left out,
/// because the MP4 index already says what they say.
pub fn to_length_prefixed(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    for unit in units(data) {
        if !matches!(
            kind(unit),
            UNIT_KIND_SPS | UNIT_KIND_PPS | UNIT_KIND_DELIMITER
        ) {
            out.extend_from_slice(&(unit.len() as u32).to_be_bytes());
            out.extend_from_slice(unit);
        }
    }
    out
}

/// The kind of a unit is in the low 5 bits of its first byte.
fn kind(unit: &[u8]) -> u8 {
    unit[0] & 0x1f
}

/// Splits data at its start codes. Units are never empty.
fn units(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = after_start_code(data);
    std::iter::from_fn(move || {
        let data = rest?;
        let end = find_start_code(data).unwrap_or(data.len());
        rest = after_start_code(&data[end..]);
        // Zeros before the next start code are padding, not part of the unit.
        let length = data[..end]
            .iter()
            .rposition(|&b| b != 0)
            .map_or(0, |i| i + 1);
        Some(&data[..length])
    })
    .filter(|unit| !unit.is_empty())
}

fn find_start_code(data: &[u8]) -> Option<usize> {
    data.windows(3).position(|bytes| bytes == [0, 0, 1])
}

fn after_start_code(data: &[u8]) -> Option<&[u8]> {
    find_start_code(data).map(|at| &data[at + 3..])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A delimiter, SPS, PPS and keyframe with both kinds of start code.
    const KEYFRAME: [u8; 28] = [
        0, 0, 0, 1, 0x09, 0x10, //
        0, 0, 0, 1, 0x67, 100, 0, 42, //
        0, 0, 1, 0x68, 0xee, //
        0, 0, 1, 0x65, 0, 0, 3, 1, 0x80,
    ];

    #[test]
    fn finds_parameter_sets() {
        let sets = ParameterSets::find(&KEYFRAME).unwrap();
        assert_eq!(sets.sps, [0x67, 100, 0, 42]);
        assert_eq!(sets.pps, [0x68, 0xee]);
        assert_eq!(ParameterSets::find(&KEYFRAME[..14]), None);
        assert_eq!(ParameterSets::find(&[]), None);
    }

    #[test]
    fn keeps_only_picture_data() {
        assert_eq!(
            to_length_prefixed(&KEYFRAME),
            [0, 0, 0, 6, 0x65, 0, 0, 3, 1, 0x80]
        );
    }
}
