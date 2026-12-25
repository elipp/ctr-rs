use std::collections::HashSet;
use std::io;

/// A subfile loaded with `LT_DRAM`: a 4-byte header giving the offset of a
/// pointer map, the payload, and the pointer map itself at the end.
///
/// ```text
/// i32 ptr_map_offset            (< 0: no pointer map, payload is the rest of the file)
/// payload ...                   (offsets below are relative to its first byte)
/// u32 num_bytes                 (at payload[ptr_map_offset]; slots = num_bytes / 4)
/// i32 slot_offsets[num_bytes/4] (low 2 bits ignored)
/// ```
///
/// Each slot names a 32-bit word in the payload that holds an offset into the
/// payload. The original game adds the payload's address to each of those
/// words (`LOAD_RunPtrMap`). Here the words stay payload-relative, which is
/// the same thing with a base of 0; use [`DramFile::relocate`] to reproduce
/// the original patching for a given base.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "DramParts", into = "DramParts")]
pub struct DramFile {
    /// Payload without the header word and without the pointer map.
    pub data: Vec<u8>,
    /// Payload offsets (4-aligned) of the words that are pointers.
    pub pointer_slots: Vec<u32>,
    /// Whether the file had a pointer map at all.
    pub has_pointer_map: bool,
    slot_set: HashSet<u32>,
}

/// What a [`DramFile`] is saved as: the set of pointer slots is made again when it is read.
#[derive(serde::Serialize, serde::Deserialize)]
struct DramParts {
    data: Vec<u8>,
    pointer_slots: Vec<u32>,
    has_pointer_map: bool,
}

impl From<DramParts> for DramFile {
    fn from(parts: DramParts) -> DramFile {
        DramFile {
            slot_set: parts.pointer_slots.iter().copied().collect(),
            data: parts.data,
            pointer_slots: parts.pointer_slots,
            has_pointer_map: parts.has_pointer_map,
        }
    }
}

impl From<DramFile> for DramParts {
    fn from(file: DramFile) -> DramParts {
        DramParts {
            data: file.data,
            pointer_slots: file.pointer_slots,
            has_pointer_map: file.has_pointer_map,
        }
    }
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// The slots of a pointer map, for a payload of `len` bytes.
fn read_pointer_map(map: &[u8], len: usize) -> io::Result<Vec<u32>> {
    let num_bytes = u32::from_le_bytes(
        map.get(..4)
            .ok_or_else(|| invalid("DRAM pointer map header truncated"))?
            .try_into()
            .unwrap(),
    ) as usize;
    let slots = map
        .get(4..4 + num_bytes / 4 * 4)
        .ok_or_else(|| invalid("DRAM pointer map runs past end of file"))?;

    let mut pointer_slots = Vec::with_capacity(slots.len() / 4);
    for raw in slots.as_chunks::<4>().0 {
        let slot = i32::from_le_bytes(*raw) as u32 & !3;
        if slot as usize + 4 > len {
            return Err(invalid(format!(
                "pointer slot {slot:#x} is outside the payload"
            )));
        }
        pointer_slots.push(slot);
    }
    Ok(pointer_slots)
}

impl DramFile {
    /// A file whose pointer map is a file of its own, as the adventure hubs' levels have it
    /// (`LevFile::Ptr`).
    pub fn parse_with_map(file: &[u8], map: &[u8]) -> io::Result<Self> {
        let mut dram = Self::parse(file)?;
        if dram.has_pointer_map {
            return Err(invalid("DRAM file has a pointer map of its own"));
        }
        dram.pointer_slots = read_pointer_map(map, dram.data.len())?;
        dram.slot_set = dram.pointer_slots.iter().copied().collect();
        dram.has_pointer_map = true;
        Ok(dram)
    }

    /// The structure at `at` and all it points to, as a file of its own with the structure first.
    ///
    /// Nothing in the file says how long a piece is, so each is taken to run up to the next thing
    /// that is pointed to. An error if the structure points before itself: the pieces of what is
    /// cut have to lie together after it.
    pub fn cut(&self, at: u32) -> io::Result<Vec<u8>> {
        let mut targets: Vec<u32> = self.pointer_slots.iter().map(|&s| self.read_u32(s)).collect();
        targets.sort_unstable();
        let len = self.data.len() as u32;
        let piece_end = |start: u32| {
            let next = targets.partition_point(|&t| t <= start);
            targets.get(next).map_or(len, |&t| t.min(len))
        };
        if at >= len {
            return Err(invalid(format!("nothing to cut at {at:#x}")));
        }
        let mut end = piece_end(at);
        // What is taken in can point further on.
        let slots = loop {
            let slots: Vec<u32> = (self.pointer_slots.iter().copied())
                .filter(|s| (at..end).contains(s))
                .collect();
            let mut reach = end;
            for &slot in &slots {
                let target = self.read_u32(slot);
                if !(at..len).contains(&target) {
                    return Err(invalid(format!(
                        "what is at {at:#x} points out of itself, to {target:#x}"
                    )));
                }
                reach = reach.max(piece_end(target));
            }
            if reach == end {
                break slots;
            }
            end = reach;
        };

        let mut data = self.data[at as usize..end as usize].to_vec();
        for &slot in &slots {
            let here = (slot - at) as usize;
            data[here..here + 4].copy_from_slice(&(self.read_u32(slot) - at).to_le_bytes());
        }
        let mut file = (data.len() as u32).to_le_bytes().to_vec();
        file.extend(data);
        file.extend((slots.len() as u32 * 4).to_le_bytes());
        for slot in slots {
            file.extend((slot - at).to_le_bytes());
        }
        Ok(file)
    }

    pub fn parse(file: &[u8]) -> io::Result<Self> {
        let word = |at: usize| -> io::Result<[u8; 4]> {
            file.get(at..at + 4)
                .map(|b| b.try_into().unwrap())
                .ok_or_else(|| invalid("DRAM file truncated"))
        };

        let map_offset = i32::from_le_bytes(word(0)?);
        let payload = &file[4..];
        if map_offset < 0 {
            return Ok(Self {
                data: payload.to_vec(),
                pointer_slots: Vec::new(),
                has_pointer_map: false,
                slot_set: HashSet::new(),
            });
        }

        let map_offset = map_offset as usize;
        let map = payload
            .get(map_offset..)
            .ok_or_else(|| invalid("DRAM pointer map offset is past end of file"))?;
        let pointer_slots = read_pointer_map(map, map_offset)?;

        Ok(Self {
            data: payload[..map_offset].to_vec(),
            slot_set: pointer_slots.iter().copied().collect(),
            pointer_slots,
            has_pointer_map: true,
        })
    }

    /// Whether the word at payload offset `at` is a pointer (listed in the pointer map).
    pub fn is_pointer(&self, at: u32) -> bool {
        self.slot_set.contains(&at)
    }

    /// Reads the payload-relative pointer stored at `slot`.
    pub fn read_u32(&self, at: u32) -> u32 {
        let at = at as usize;
        u32::from_le_bytes(self.data[at..at + 4].try_into().unwrap())
    }

    /// Applies `LOAD_RunPtrMap` for a payload that lives at address `base`:
    /// every pointer slot gets `base` added (wrapping, like the 32-bit original).
    pub fn relocate(&mut self, base: u32) {
        for &slot in &self.pointer_slots {
            let at = slot as usize;
            let v = u32::from_le_bytes(self.data[at..at + 4].try_into().unwrap());
            self.data[at..at + 4].copy_from_slice(&v.wrapping_add(base).to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(payload: &[u8], slots: &[u32]) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend((payload.len() as i32).to_le_bytes());
        f.extend(payload);
        f.extend((slots.len() as u32 * 4).to_le_bytes());
        for s in slots {
            f.extend(s.to_le_bytes());
        }
        f
    }

    #[test]
    fn splits_payload_and_pointer_map() {
        let mut payload = vec![0u8; 16];
        payload[4..8].copy_from_slice(&8u32.to_le_bytes()); // points at offset 8
        payload[12..16].copy_from_slice(&0u32.to_le_bytes());
        // Low bits of a slot are ignored (the game masks them off).
        let mut dram = DramFile::parse(&file(&payload, &[4, 12 | 3])).unwrap();
        assert_eq!(dram.data.len(), 16);
        assert_eq!(dram.pointer_slots, [4, 12]);

        dram.relocate(0x8001_0000);
        assert_eq!(dram.read_u32(4), 0x8001_0008);
        assert_eq!(dram.read_u32(12), 0x8001_0000);
    }

    #[test]
    fn negative_offset_means_no_pointer_map() {
        let mut f = (-1i32).to_le_bytes().to_vec();
        f.extend([1, 2, 3, 4]);
        let dram = DramFile::parse(&f).unwrap();
        assert!(!dram.has_pointer_map);
        assert_eq!(dram.data, [1, 2, 3, 4]);
    }

    #[test]
    fn a_map_can_be_a_file_of_its_own() {
        let mut lev = (-1i32).to_le_bytes().to_vec();
        lev.extend([0u8; 8]);
        let map = [4u32, 4].map(u32::to_le_bytes).concat();
        let dram = DramFile::parse_with_map(&lev, &map).unwrap();
        assert_eq!(dram.pointer_slots, [4]);
        assert!(DramFile::parse_with_map(&file(&[0; 8], &[]), &map).is_err());
    }

    #[test]
    fn a_cut_has_what_the_structure_points_to_and_no_more() {
        // 0: a list of the structures at 8 and 24. The one at 8 points to 16, which points to 20.
        let words = [8u32, 24, 16, 0xaa, 20, 0xbb, 0xcc, 0xdd];
        let payload = words.map(u32::to_le_bytes).concat();
        let dram = DramFile::parse(&file(&payload, &[0, 4, 8, 16])).unwrap();

        let cut = DramFile::parse(&dram.cut(8).unwrap()).unwrap();
        assert_eq!(cut.data, [8u32, 0xaa, 12, 0xbb].map(u32::to_le_bytes).concat());
        assert_eq!(cut.pointer_slots, [0, 8]);
        // The last one runs to the end of the payload.
        let last = DramFile::parse(&dram.cut(24).unwrap()).unwrap();
        assert_eq!(last.data, [0xccu32, 0xdd].map(u32::to_le_bytes).concat());

        // One that points back at what is before it.
        let back = DramFile::parse(&file(&[4u32, 0].map(u32::to_le_bytes).concat(), &[0, 4])).unwrap();
        assert!(back.cut(4).is_err());
        assert!(back.cut(8).is_err());
    }

    #[test]
    fn rejects_corrupt_maps() {
        // Map claims more slots than the file holds.
        let mut f = file(&[0; 8], &[0]);
        f[4 + 8..4 + 12].copy_from_slice(&0x1000u32.to_le_bytes());
        assert!(DramFile::parse(&f).is_err());
        // Slot points outside the payload.
        assert!(DramFile::parse(&file(&[0; 8], &[8])).is_err());
    }
}
