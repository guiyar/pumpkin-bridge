/// We anchor on the latest `total_ticks` we saw, then advance it by the change in
/// `game_time` to get a continuously-updating daytime phase.
#[derive(Clone, Copy)]
pub struct TimeState {
    /// the most recent world-clock total_ticks (daylight-cycle tick counter).
    pub clock_total: u64,
    /// the game_time value that was present when `clock_total` was last updated.
    pub anchor_game_time: u64,
}

impl Default for TimeState {
    fn default() -> Self {
        Self {
            clock_total: 0,
            anchor_game_time: 0,
        }
    }
}

#[derive(Clone, PartialEq, Copy)]
pub enum Dimensions {
    Overworld,
    Nether,
    End,
    Custom, // assumes overworld height
}

impl Dimensions {
    pub const fn get_y_bounds(self: Self) -> (i16, i16) {
        match self {
            Dimensions::Nether => (0, 255), // worldgen limit is 128, but players can go above that
            Dimensions::End => (0, 255),
            Dimensions::Overworld => (-64, 320),
            Dimensions::Custom => (-64, 320),
        }
    }
}

// tracks whether we're between a ChunkBatchStart and its ChunkBatchFinished
#[derive(Clone, Copy, Default)]
pub struct ChunkBatchState {
    pub active: bool,
}

// default for sections we never got light data for
const UNKNOWN_LIGHT: u8 = 14;

#[derive(Clone, Default)]
pub struct LightCache {
    pub delivery: TerrainDelivery,
    sections: std::collections::HashMap<(i16, i16, i16), ([u8; 4096], [u8; 4096])>,
}

impl LightCache {
    pub fn store(
        &mut self,
        x_pos: i16,
        y_pos: i16,
        z_pos: i16,
        sky: [u8; 4096],
        block: [u8; 4096],
    ) {
        self.sections.insert((x_pos, y_pos, z_pos), (sky, block));
    }

    // same indexing as state_array, minecraft X-handedness
    pub fn get_section(&self, x_pos: i16, y_pos: i16, z_pos: i16) -> ([u8; 4096], [u8; 4096]) {
        self.sections
            .get(&(x_pos, y_pos, z_pos))
            .copied()
            .unwrap_or(([UNKNOWN_LIGHT; 4096], [UNKNOWN_LIGHT; 4096]))
    }

    pub fn get_node(&self, x: i32, y: i32, z: i32) -> (u8, u8) {
        let (Ok(x_section), Ok(y_section), Ok(z_section)) = (
            i16::try_from(x.div_euclid(16)),
            i16::try_from(y.div_euclid(16)),
            i16::try_from(z.div_euclid(16)),
        ) else {
            return (UNKNOWN_LIGHT, UNKNOWN_LIGHT);
        };
        let section = (x_section, y_section, z_section);
        let idx = x.rem_euclid(16) as usize
            + (y.rem_euclid(16) as usize) * 16
            + (z.rem_euclid(16) as usize) * 256;
        match self.sections.get(&section) {
            Some((sky, block)) => (sky[idx], block[idx]),
            None => (UNKNOWN_LIGHT, UNKNOWN_LIGHT),
        }
    }

    // empties the cache, returns positions of every section that was stored
    pub fn take_positions(&mut self) -> Vec<(i16, i16, i16)> {
        self.sections.drain().map(|(pos, _)| pos).collect()
    }
}

type MapBlock = glam::I16Vec3;

#[derive(Clone, Default)]
pub struct TerrainDelivery {
    available: std::collections::HashSet<MapBlock>,
    pending: std::collections::HashMap<MapBlock, std::collections::VecDeque<bool>>,
}

impl TerrainDelivery {
    pub fn sent(&mut self, block: MapBlock, terrain: bool) {
        self.pending.entry(block).or_default().push_back(terrain);
    }

    pub fn acknowledge(&mut self, block: MapBlock) {
        if let Some(queue) = self.pending.get_mut(&block) {
            if queue.pop_front() == Some(true) {
                self.available.insert(block);
            }
            if queue.is_empty() {
                self.pending.remove(&block);
            }
        }
    }

    pub fn invalidate(&mut self, block: MapBlock) {
        self.available.remove(&block);
        if let Some(queue) = self.pending.get_mut(&block) {
            queue.iter_mut().for_each(|valid| *valid = false);
        }
    }

    pub fn reset(&mut self) {
        self.available.clear();
        for queue in self.pending.values_mut() {
            queue.iter_mut().for_each(|valid| *valid = false);
        }
    }

    pub fn needs_send(&self, block: MapBlock) -> bool {
        !self.available.contains(&block)
            && !self
                .pending
                .get(&block)
                .is_some_and(|queue| queue.contains(&true))
    }

    pub fn forget_column(&mut self, x: i16, z: i16) {
        self.available.retain(|block| block.x != x || block.z != z);
        for (block, queue) in &mut self.pending {
            if block.x == x && block.z == z {
                queue.iter_mut().for_each(|valid| *valid = false);
            }
        }
    }

    pub fn ready(&self, required: &[MapBlock]) -> bool {
        required.iter().all(|block| self.available.contains(block))
    }
}

pub fn checked_mapblock(x: i32, y: i32, z: i32) -> Option<MapBlock> {
    const LIMIT: i32 = 31007 / 16;
    let x = x.checked_neg()?.checked_sub(1)?;
    [x, y, z]
        .iter()
        .all(|v| (-LIMIT - 1..=LIMIT).contains(v))
        .then(|| glam::i16vec3(x as i16, y as i16, z as i16))
}

pub fn required_blocks(pos: glam::Vec3) -> Option<Vec<MapBlock>> {
    let p = pos / 10.0;
    let low = (p + glam::vec3(-0.31, -0.1, -0.31) + 0.5).floor();
    let high = (p + glam::vec3(0.31, 1.7, 0.31) + 0.5).floor();
    if !low.is_finite()
        || !high.is_finite()
        || low.min_element() < -31007.0
        || high.max_element() > 31007.0
    {
        return None;
    }
    let low = low.as_ivec3() >> 4_i32;
    let high = high.as_ivec3() >> 4_i32;
    let mut required = Vec::new();
    for x in low.x..=high.x {
        for y in low.y..=high.y {
            for z in low.z..=high.z {
                required.push(glam::i16vec3(x as i16, y as i16, z as i16));
            }
        }
    }
    Some(required)
}

#[cfg(test)]
mod terrain_tests {
    use super::*;

    #[test]
    fn stale_acknowledgement_after_world_reset_does_not_release_terrain() {
        let mut delivery = TerrainDelivery::default();
        let block = glam::i16vec3(-1, 0, 0);
        delivery.sent(block, true);
        delivery.reset();
        delivery.sent(block, false);
        delivery.sent(block, true);
        for _ in 0..2 {
            delivery.acknowledge(block);
            assert!(!delivery.ready(&[block]));
        }
        delivery.acknowledge(block);
        assert!(delivery.ready(&[block]));
        delivery.invalidate(block);
        delivery.acknowledge(block);
        assert!(!delivery.ready(&[block]));
    }

    #[test]
    fn footprint_crosses_chunk_and_section_edges() {
        let required = required_blocks(glam::vec3(155.0, 155.0, 155.0)).unwrap();
        assert_eq!(required.len(), 8);
        assert!(required_blocks(glam::Vec3::splat(f32::NAN)).is_none());
        assert!(checked_mapblock(i32::MIN, 0, 0).is_none());
    }
}
