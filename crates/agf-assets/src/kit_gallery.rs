//! Re-exported from `agf-wb-kit::kit_gallery` (WBC kit slice).
pub use agf_wb_kit::kit_gallery::*;

#[cfg(test)]
mod tests {
    use agf_wb_kit::kit_gallery::*;
    use anyhow::Result;

    #[test]
    fn every_kit_has_a_gallery_of_its_pieces() -> Result<()> {
        for id in crate::kit::shipped_kit_ids()? {
            let kit = crate::kit::load_kit(&id)?;
            let (mesh, slots, ids) = gallery(&kit, 1)?;
            assert_eq!(mesh.parts.len(), slots.len());
            assert!(ids.len() + 1 >= kit.pieces.len(), "{id}: {ids:?}");
            assert!(
                mesh.bounds[1][0] > (ids.len() as f32 - 1.5) * SLOT_M,
                "{id}"
            );
        }
        Ok(())
    }
}
