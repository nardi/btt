//! The track lengths between stations, which a bundle file can contain before the bundle itself.
//!
//! The lengths are in a section of their own and not in `TimetableBundle`, so that they do not
//! change the format version of the bundle. `rkyv` reads the root of an archive from the end of
//! the bytes and refers to all other values by relative offsets. An app that does not know the
//! section therefore reads the bundle after it as before.

use std::ops::Range;

use rkyv::util::AlignedVec;
use rkyv::{Archive, Deserialize, Serialize, rancor};
use rustc_hash::FxHashMap;

use crate::format::BundleStationIndex;
use crate::loaded::BundleLoadError;

/// Marks the start of a bundle file that contains track lengths.
const SECTION_MAGIC: [u8; 8] = *b"BTTTRACK";

/// Changes whenever the layout of `TrackLengths` changes. The loader ignores a section with
/// another version.
const SECTION_VERSION: u32 = 1;

/// Size of the magic number, the version and the size of the archive, with padding.
const SECTION_HEADER_BYTES: usize = 32;

/// Alignment of both archives in the file, which is the alignment of `AlignedVec`.
const ARCHIVE_ALIGNMENT: usize = 16;

/// The length of the track between pairs of stations that follow each other on a train.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct TrackLengths {
    /// One entry per pair of stations, in order of the pair.
    entries: Vec<TrackLength>,
}

/// The length of the track between two stations.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
struct TrackLength {
    /// The station with the lower index.
    lower_station: u32,
    /// The station with the higher index.
    higher_station: u32,
    /// Length of the track in metres.
    metres: u32,
}

impl TrackLengths {
    /// Returns the track lengths of pairs of stations. The order of the two stations in a pair
    /// does not matter.
    pub fn from_pairs(
        metres_by_pair: &FxHashMap<(BundleStationIndex, BundleStationIndex), u32>,
    ) -> Self {
        let mut entries: Vec<TrackLength> = metres_by_pair
            .iter()
            .map(|(&(one, other), &metres)| TrackLength {
                lower_station: one.0.min(other.0),
                higher_station: one.0.max(other.0),
                metres,
            })
            .collect();
        entries.sort_unstable_by_key(|entry| {
            (entry.lower_station, entry.higher_station, entry.metres)
        });
        entries.dedup_by_key(|entry| (entry.lower_station, entry.higher_station));
        Self { entries }
    }

    /// Returns the number of station pairs with a track length.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether no station pair has a track length.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the bytes of the section, padded so that an archive can follow it. The section
    /// of empty track lengths has no bytes.
    pub(crate) fn archived_section(&self) -> Result<AlignedVec, BundleLoadError> {
        let mut section = AlignedVec::new();
        if self.is_empty() {
            return Ok(section);
        }
        let archive = rkyv::to_bytes::<rancor::Error>(self).map_err(BundleLoadError::Corrupt)?;
        section.extend_from_slice(&SECTION_MAGIC);
        section.extend_from_slice(&SECTION_VERSION.to_le_bytes());
        section.resize(ARCHIVE_ALIGNMENT, 0);
        section.extend_from_slice(&(archive.len() as u64).to_le_bytes());
        section.resize(SECTION_HEADER_BYTES, 0);
        section.extend_from_slice(&archive);
        section.resize(section.len().next_multiple_of(ARCHIVE_ALIGNMENT), 0);
        Ok(section)
    }
}

/// Where the validated archive of the track lengths is in the bytes of a bundle file.
pub(crate) struct TrackLengthsRange(Range<usize>);

/// Finds and validates the track lengths in the bytes of a bundle file. Returns `None` for a file
/// without the section or with a section of another version.
pub(crate) fn split_track_lengths(
    bytes: &[u8],
) -> Result<Option<TrackLengthsRange>, BundleLoadError> {
    let Some(header) = bytes.get(..SECTION_HEADER_BYTES) else {
        return Ok(None);
    };
    if header[..8] != SECTION_MAGIC || header[8..12] != SECTION_VERSION.to_le_bytes() {
        return Ok(None);
    }
    let mut size = [0; 8];
    size.copy_from_slice(&header[16..24]);
    // A size beyond the file gives a range that `get` rejects below.
    let end = usize::try_from(u64::from_le_bytes(size))
        .unwrap_or(usize::MAX)
        .saturating_add(SECTION_HEADER_BYTES);
    let range = SECTION_HEADER_BYTES..end;
    let archive = bytes.get(range.clone()).unwrap_or_default();
    rkyv::access::<ArchivedTrackLengths, rancor::Error>(archive)
        .map_err(BundleLoadError::Corrupt)?;
    Ok(Some(TrackLengthsRange(range)))
}

impl TrackLengthsRange {
    /// Returns the archived track lengths. `bytes` must be the bytes that
    /// `split_track_lengths` validated.
    fn archived<'bytes>(&self, bytes: &'bytes [u8]) -> &'bytes ArchivedTrackLengths {
        // SAFETY: `split_track_lengths` checked this range of these bytes with `rkyv::access`,
        // and the bytes of a loaded bundle never change.
        #[allow(unsafe_code)]
        unsafe {
            rkyv::access_unchecked::<ArchivedTrackLengths>(&bytes[self.0.clone()])
        }
    }

    /// Returns every pair of stations with the length of the track between them in metres.
    /// `bytes` must be the bytes that `split_track_lengths` validated.
    pub(crate) fn track_lengths<'bytes>(
        &self,
        bytes: &'bytes [u8],
    ) -> impl Iterator<Item = (BundleStationIndex, BundleStationIndex, u32)> + use<'bytes> {
        self.archived(bytes).entries.iter().map(|entry| {
            (
                BundleStationIndex(entry.lower_station.to_native()),
                BundleStationIndex(entry.higher_station.to_native()),
                entry.metres.to_native(),
            )
        })
    }
}
