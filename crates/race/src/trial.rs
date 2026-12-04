//! Retail's time-trial ghosts, N. Tropy's and N. Oxide's, as times to beat: a best under a ghost's
//! time beats it, with no unlocking in between (retail opens N. Tropy with a time of its own, then
//! takes one more ghost per race).

/// Which ghost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ghost {
    NTropy,
    NOxide,
}

/// The finish times of the ghosts of the racing tracks' time-trial LEVs (by `LevelId`), N. Tropy's
/// and N. Oxide's, in the clock's units: `GhostHeader::timeElapsedInRace`, which is what
/// retail's end of race compares with (`gGT->timeToBeatInTimeTrial_ForCurrentEvent`). 3 laps.
/// On Cortex Castle and Oxide Station they are slower than the time that opens N. Tropy
/// (`metaDataLEV[].timeTrial`); they are as on the disc.
const GHOST_TIMES: [[i32; 2]; 18] = [
    [102722, 93698],
    [104715, 96747],
    [103132, 86274],
    [96667, 87350],
    [122983, 111242],
    [120271, 100565],
    [98460, 82281],
    [201262, 183105],
    [135805, 114494],
    [142363, 130444],
    [163368, 148476],
    [170392, 153476],
    [180710, 162507],
    [222031, 204944],
    [96815, 87121],
    [225518, 215371],
    [131435, 115890],
    [136242, 120817],
];

/// `ghost`'s time on `track` (a `LevelId`) with `laps`. None on a track or lap count retail has
/// no ghosts for.
pub fn time(track: u32, laps: u8, ghost: Ghost) -> Option<i32> {
    let times = GHOST_TIMES.get(track as usize).filter(|_| laps == 3)?;
    Some(times[ghost as usize])
}

/// Whether a best of `final_ms` beats `ghost` on `track` with `laps`: strictly under, as retail.
pub fn beaten(track: u32, laps: u8, ghost: Ghost, final_ms: i32) -> bool {
    time(track, laps, ghost).is_some_and(|time| final_ms < time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ghost_is_beaten_strictly_under_its_time() {
        assert!(!beaten(0, 3, Ghost::NTropy, 102722));
        assert!(beaten(0, 3, Ghost::NTropy, 102721));
        assert!(!beaten(0, 3, Ghost::NOxide, 102721));
        assert!(beaten(0, 3, Ghost::NOxide, 93697));
        assert!(!beaten(0, 5, Ghost::NTropy, 1));
        assert!(!beaten(18, 3, Ghost::NTropy, 1));
    }

    #[test]
    fn n_oxide_is_faster_than_n_tropy_everywhere() {
        for times in GHOST_TIMES {
            assert!(times[1] < times[0]);
        }
    }
}
