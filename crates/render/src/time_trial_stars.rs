//! The star a track select row shows for each of N. Tropy's and N. Oxide's ghosts beaten there,
//! for the UI to colour per ghost.

use loader::icons::IconGroup;
use loader::vram::Vram;

use crate::hud_icons;
use crate::mesh::Atlas;
use crate::minimap::ICON_GROUP;

/// The star's index in the same icon group as the minimap's dots.
pub const STAR_ICON: usize = 0x37;

/// The star from a racer pack's `groups`. `None` if the pack lacks it.
pub fn star_image(groups: &[IconGroup], vram: &Vram) -> Option<Atlas> {
    hud_icons::group_icon_at(groups, vram, ICON_GROUP, STAR_ICON)
}

#[cfg(test)]
mod tests {
    use super::*;
    use loader::bigindex::BigIndex;
    use loader::disc::open_bigfile;
    use loader::dram::DramFile;
    use loader::icons::parse_groups;
    use loader::vram::parse_vram_file;

    #[test]
    fn needs_disc_the_pack_has_the_star() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/ctr-u.bin");
        let Ok((mut disc, big)) = open_bigfile(&path) else {
            return;
        };
        let mut vram = Vram::default();
        for img in
            parse_vram_file(&big.read(&mut disc, BigIndex::SHARED_MPK_VRM.get()).unwrap()).unwrap()
        {
            vram.upload(&img).unwrap();
        }
        let pack = big.read(&mut disc, BigIndex::ARCADE_1P_PACK.get()).unwrap();
        let groups = parse_groups(&DramFile::parse(&pack).unwrap()).unwrap();
        let star = star_image(&groups, &vram).expect("the pack has the star");
        assert!(star.rgba.chunks(4).any(|p| p[3] != 0), "the star is clear");
    }
}
